//! Live state: each routed device's gateway, and one shared dialer per route.
//!
//! In memory only. A gateway exists while a device with a route runs; a
//! route's dialer exists while at least one device uses it, and is closed
//! when the last one leaves.

use super::dial;
use super::gateway::{Gateway, StateListener};
use super::model::{DeviceRoute, RouteCoverage};
use super::upstream::{DialError, DialFuture, Dialer, SharedDialer, Target, Upstream};
use crate::nettools::proxy::ProxyConfig;
use std::collections::{BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

/// After an engine fails to start, dials wait this long before it is tried
/// again, so a broken route does not restart its engine for every connection.
const RETRY_AFTER: Duration = Duration::from_secs(10);

/// A route's dialer, built on first use and shared by every device on it.
pub struct RouteDialer {
  upstream: Upstream,
  data_root: PathBuf,
  built: Mutex<Option<SharedDialer>>,
  building: tokio::sync::Mutex<()>,
  last_error: Mutex<Option<(Instant, DialError)>>,
}

impl RouteDialer {
  pub fn new(upstream: Upstream, data_root: &Path) -> Self {
    Self {
      upstream,
      data_root: data_root.to_path_buf(),
      built: Mutex::new(None),
      building: tokio::sync::Mutex::new(()),
      last_error: Mutex::new(None),
    }
  }

  pub fn upstream(&self) -> &Upstream {
    &self.upstream
  }

  /// The engine's dialer, started if it is not running yet.
  pub async fn ready(&self) -> Result<SharedDialer, DialError> {
    if let Some(dialer) = lock(&self.built).clone() {
      return Ok(dialer);
    }
    let _one_build = self.building.lock().await;
    if let Some(dialer) = lock(&self.built).clone() {
      return Ok(dialer);
    }
    if let Some((at, error)) = lock(&self.last_error).clone()
      && at.elapsed() < RETRY_AFTER
    {
      return Err(error);
    }
    match dial::build(&self.upstream, &self.data_root).await {
      Ok(dialer) => {
        *lock(&self.built) = Some(dialer.clone());
        *lock(&self.last_error) = None;
        Ok(dialer)
      }
      Err(error) => {
        *lock(&self.last_error) = Some((Instant::now(), error.clone()));
        Err(error)
      }
    }
  }
}

impl Dialer for RouteDialer {
  fn dial<'a>(&'a self, target: &'a Target) -> DialFuture<'a> {
    Box::pin(async move { self.ready().await?.dial(target).await })
  }

  fn close(&self) {
    if let Some(dialer) = lock(&self.built).take() {
      dialer.close();
    }
  }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(|p| p.into_inner())
}

struct DeviceSlot {
  gateway: Gateway,
  /// Emulator instances of the device that use this gateway: the primary
  /// and any fan-out siblings.
  instances: BTreeSet<String>,
}

struct RouteUse {
  dialer: Arc<RouteDialer>,
  devices: BTreeSet<String>,
}

#[derive(Default)]
pub struct Runtime {
  devices: Mutex<HashMap<String, DeviceSlot>>,
  routes: Mutex<HashMap<String, RouteUse>>,
  listener: RwLock<Option<StateListener>>,
  /// Serialises attach and rebuild, which await between their steps.
  ops: tokio::sync::Mutex<()>,
}

/// What [`Runtime::attach`] did.
pub struct Attached {
  /// The proxy to give the emulator.
  pub proxy: ProxyConfig,
  /// True when the gateway is new, so a running emulator has to be told.
  pub created: bool,
}

impl Runtime {
  pub fn new() -> Self {
    Self::default()
  }

  /// Called with every device state change of every gateway.
  pub fn set_listener(&self, listener: StateListener) {
    if let Ok(mut slot) = self.listener.write() {
      *slot = Some(listener);
    }
  }

  fn listener(&self) -> Option<StateListener> {
    self.listener.read().ok().and_then(|slot| slot.clone())
  }

  /// Give `device_id` a gateway on `route_id`, or move its gateway there.
  /// `instance_ids` are counted as users of the gateway. `coverage` replaces
  /// the current one; `None` keeps it.
  pub async fn attach(
    &self,
    device_id: &str,
    instance_ids: &[String],
    route_id: &str,
    upstream: &Upstream,
    coverage: Option<RouteCoverage>,
    data_root: &Path,
  ) -> io::Result<Attached> {
    let _one_at_a_time = self.ops.lock().await;
    {
      let mut devices = lock(&self.devices);
      if let Some(slot) = devices.get_mut(device_id) {
        slot.instances.extend(instance_ids.iter().cloned());
        let old_route = slot.gateway.route_id();
        if old_route != route_id {
          let dialer = self.join_route(route_id, device_id, upstream, data_root);
          let coverage = coverage.unwrap_or_else(|| slot.gateway.coverage());
          slot.gateway.swap(route_id, dialer.clone(), coverage);
          warm(&slot.gateway, route_id, dialer);
          self.leave_route(&old_route, device_id);
        } else if let Some(coverage) = coverage {
          slot.gateway.set_coverage(coverage);
        }
        return Ok(Attached {
          proxy: slot.gateway.proxy(),
          created: false,
        });
      }
    }
    let dialer = self.join_route(route_id, device_id, upstream, data_root);
    let gateway = match Gateway::start(
      device_id,
      route_id,
      dialer.clone(),
      coverage.unwrap_or(RouteCoverage::TCP_ONLY),
      self.listener(),
    )
    .await
    {
      Ok(gateway) => gateway,
      Err(error) => {
        self.leave_route(route_id, device_id);
        return Err(error);
      }
    };
    warm(&gateway, route_id, dialer);
    let proxy = gateway.proxy();
    lock(&self.devices).insert(
      device_id.to_string(),
      DeviceSlot {
        gateway,
        instances: instance_ids.iter().cloned().collect(),
      },
    );
    Ok(Attached {
      proxy,
      created: true,
    })
  }

  /// One instance of the device stopped. The gateway closes when no instance
  /// of the device is left. Returns true when it closed.
  pub fn release(&self, device_id: &str, instance_id: &str) -> bool {
    let slot = {
      let mut devices = lock(&self.devices);
      let Some(slot) = devices.get_mut(device_id) else {
        return false;
      };
      slot.instances.remove(instance_id);
      slot.gateway.revoke_launch(instance_id);
      if !slot.instances.is_empty() {
        return false;
      }
      devices.remove(device_id)
    };
    slot.is_some_and(|slot| self.close_slot(device_id, slot))
  }

  /// Close the device's gateway whatever runs on it.
  pub fn detach(&self, device_id: &str) -> bool {
    let slot = lock(&self.devices).remove(device_id);
    slot.is_some_and(|slot| self.close_slot(device_id, slot))
  }

  fn close_slot(&self, device_id: &str, slot: DeviceSlot) -> bool {
    let route_id = slot.gateway.route_id();
    slot.gateway.shutdown();
    drop(slot);
    self.leave_route(&route_id, device_id);
    true
  }

  /// Close every gateway and every route, for app exit. Returns the number
  /// of gateways closed.
  pub fn release_all(&self) -> usize {
    let slots: Vec<DeviceSlot> = lock(&self.devices).drain().map(|(_, slot)| slot).collect();
    let count = slots.len();
    for slot in &slots {
      slot.gateway.shutdown();
    }
    drop(slots);
    let routes: Vec<RouteUse> = lock(&self.routes).drain().map(|(_, used)| used).collect();
    for used in routes {
      used.dialer.close();
    }
    count
  }

  pub fn snapshot(&self, device_id: &str) -> Option<DeviceRoute> {
    lock(&self.devices)
      .get(device_id)
      .map(|slot| slot.gateway.snapshot())
  }

  pub fn set_coverage(&self, device_id: &str, coverage: RouteCoverage) {
    if let Some(slot) = lock(&self.devices).get(device_id) {
      slot.gateway.set_coverage(coverage);
    }
  }

  pub fn mark_failed(&self, device_id: &str, message: &str) {
    if let Some(slot) = lock(&self.devices).get(device_id) {
      slot.gateway.mark_failed(message);
    }
  }

  pub fn proxy(&self, device_id: &str) -> Option<ProxyConfig> {
    lock(&self.devices)
      .get(device_id)
      .map(|slot| slot.gateway.proxy())
  }

  /// The proxy for one instance's command line, with credentials of its own.
  /// `None` when the device has no gateway.
  pub fn launch_proxy(
    &self,
    device_id: &str,
    instance_id: &str,
  ) -> Option<io::Result<ProxyConfig>> {
    lock(&self.devices)
      .get(device_id)
      .map(|slot| slot.gateway.launch_proxy(instance_id))
  }

  /// Instances of the device that still use their launch credentials.
  pub fn pending_launch(&self, device_id: &str) -> Vec<String> {
    lock(&self.devices)
      .get(device_id)
      .map(|slot| slot.gateway.pending_launch())
      .unwrap_or_default()
  }

  pub fn revoke_launch(&self, device_id: &str, instance_id: &str) {
    if let Some(slot) = lock(&self.devices).get(device_id) {
      slot.gateway.revoke_launch(instance_id);
    }
  }

  /// A check through the route passed: every gateway on it counts as working.
  pub fn mark_proven(&self, route_id: &str) {
    for slot in lock(&self.devices).values() {
      if slot.gateway.route_id() == route_id {
        slot.gateway.mark_proven();
      }
    }
  }

  /// The live dialer of a route, when a device uses it.
  pub fn route_dialer(&self, route_id: &str) -> Option<Arc<RouteDialer>> {
    lock(&self.routes)
      .get(route_id)
      .map(|used| used.dialer.clone())
  }

  /// The route's settings changed: start a new dialer, move every device on
  /// the route to it, and close the old one.
  pub async fn rebuild(&self, route_id: &str, upstream: &Upstream, data_root: &Path) {
    let _one_at_a_time = self.ops.lock().await;
    let (old, new, devices) = {
      let mut routes = lock(&self.routes);
      let Some(used) = routes.get_mut(route_id) else {
        return;
      };
      let new = Arc::new(RouteDialer::new(upstream.clone(), data_root));
      let old = std::mem::replace(&mut used.dialer, new.clone());
      (old, new, used.devices.clone())
    };
    {
      let slots = lock(&self.devices);
      for device in devices {
        if let Some(slot) = slots.get(&device) {
          let coverage = slot.gateway.coverage();
          slot.gateway.swap(route_id, new.clone(), coverage);
          warm(&slot.gateway, route_id, new.clone());
        }
      }
    }
    old.close();
  }

  fn join_route(
    &self,
    route_id: &str,
    device_id: &str,
    upstream: &Upstream,
    data_root: &Path,
  ) -> Arc<RouteDialer> {
    let mut routes = lock(&self.routes);
    let used = routes
      .entry(route_id.to_string())
      .or_insert_with(|| RouteUse {
        dialer: Arc::new(RouteDialer::new(upstream.clone(), data_root)),
        devices: BTreeSet::new(),
      });
    used.devices.insert(device_id.to_string());
    used.dialer.clone()
  }

  fn leave_route(&self, route_id: &str, device_id: &str) {
    let closing = {
      let mut routes = lock(&self.routes);
      let Some(used) = routes.get_mut(route_id) else {
        return;
      };
      used.devices.remove(device_id);
      if used.devices.is_empty() {
        routes.remove(route_id).map(|used| used.dialer)
      } else {
        None
      }
    };
    if let Some(dialer) = closing {
      dialer.close();
    }
  }
}

/// Start the route's engine now rather than at the first connection, so a
/// route that cannot start shows as failed at once.
fn warm(gateway: &Gateway, route_id: &str, dialer: Arc<RouteDialer>) {
  let reporter = gateway.reporter(route_id);
  tokio::spawn(async move {
    if let Err(error) = dialer.ready().await {
      reporter.fail(&error.message);
    }
  });
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::egress::model::RouteState;
  use crate::egress::testing;

  fn socks(port: u16) -> Upstream {
    Upstream::Socks5 {
      host: "127.0.0.1".into(),
      port,
      username: None,
      password: None,
    }
  }

  fn ids(id: &str) -> Vec<String> {
    vec![id.to_string()]
  }

  fn root() -> &'static Path {
    Path::new("/nonexistent")
  }

  #[tokio::test]
  async fn devices_on_one_route_share_its_dialer_until_the_last_leaves() {
    let runtime = Runtime::new();
    let proxy = testing::socks5(None).await;
    let up = socks(proxy.addr.port());
    let a = runtime
      .attach("a", &ids("a#1"), "r1", &up, None, root())
      .await
      .expect("a");
    assert!(a.created);
    runtime
      .attach("b", &ids("b#1"), "r1", &up, None, root())
      .await
      .expect("b");
    let shared = runtime.route_dialer("r1").expect("dialer");
    assert!(runtime.release("a", "a#1"));
    let still = runtime.route_dialer("r1").expect("b still uses it");
    assert!(Arc::ptr_eq(&shared, &still), "one dialer for both devices");
    assert!(runtime.release("b", "b#1"));
    assert!(runtime.route_dialer("r1").is_none());
    assert!(!runtime.release("b", "b#1"), "a second release is harmless");
  }

  #[tokio::test]
  async fn a_gateway_stays_while_a_sibling_instance_runs() {
    let runtime = Runtime::new();
    let up = socks(testing::socks5(None).await.addr.port());
    let first = runtime
      .attach("d", &ids("d#1"), "r", &up, None, root())
      .await
      .expect("first");
    let second = runtime
      .attach("d", &ids("d#2"), "r", &up, None, root())
      .await
      .expect("second");
    assert!(!second.created);
    assert_eq!(first.proxy, second.proxy, "siblings share the gateway");
    assert!(!runtime.release("d", "d#1"));
    assert!(runtime.snapshot("d").is_some());
    assert!(runtime.release("d", "d#2"));
    assert!(runtime.snapshot("d").is_none());
  }

  #[tokio::test]
  async fn moving_a_device_keeps_its_gateway_and_frees_the_old_route() {
    let runtime = Runtime::new();
    let one = socks(testing::socks5(None).await.addr.port());
    let two = socks(testing::socks5(None).await.addr.port());
    let before = runtime
      .attach("d", &ids("d#1"), "r1", &one, None, root())
      .await
      .expect("attach");
    let after = runtime
      .attach("d", &[], "r2", &two, None, root())
      .await
      .expect("move");
    assert!(!after.created);
    assert_eq!(before.proxy, after.proxy, "the emulator keeps its proxy");
    assert!(runtime.route_dialer("r1").is_none());
    assert!(runtime.route_dialer("r2").is_some());
    assert_eq!(
      runtime.snapshot("d").expect("snapshot").route_id.as_deref(),
      Some("r2")
    );
    assert!(runtime.detach("d"));
    assert!(runtime.route_dialer("r2").is_none());
  }

  #[tokio::test]
  async fn an_engine_that_cannot_start_marks_the_device_failed_at_once() {
    let runtime = Runtime::new();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    runtime.set_listener(Arc::new(move |route: DeviceRoute| {
      sink.lock().expect("events").push(route);
    }));
    let wireguard = Upstream::WireGuard(crate::egress::upstream::WireGuardConfig {
      private_key: "k".into(),
      addresses: vec![],
      dns: vec![],
      mtu: None,
      peer_public_key: "p".into(),
      preshared_key: None,
      endpoint: "wg.example:51820".into(),
      allowed_ips: vec![],
      persistent_keepalive: None,
    });
    runtime
      .attach("d", &ids("d#1"), "wg", &wireguard, None, root())
      .await
      .expect("attach");
    for _ in 0..50 {
      if runtime
        .snapshot("d")
        .is_some_and(|s| s.state == RouteState::Failed)
      {
        break;
      }
      tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let state = runtime.snapshot("d").expect("snapshot");
    assert_eq!(state.state, RouteState::Failed);
    assert!(state.error.is_some_and(|e| e.contains("WireGuard")));
    assert!(!events.lock().expect("events").is_empty());
    assert_eq!(runtime.release_all(), 1);
  }
}
