//! Live state: the gateway of each app with a route, and one shared dialer
//! per route.
//!
//! In memory only. A gateway exists while the app runs. The dialer of a route
//! exists while at least one app uses it.

use super::dial;
use super::gateway::{Gateway, StateListener};
use super::upstream::{DialError, DialFuture, Dialer, SharedDialer, Target, Upstream};
use std::collections::{BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

/// After an engine fails to start, dials wait this long before it is tried
/// again, so a broken route does not restart its engine for every connection.
const RETRY_AFTER: Duration = Duration::from_secs(10);

/// A route's dialer, built on first use and shared by every app on it.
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

struct RouteUse {
  dialer: Arc<RouteDialer>,
  users: BTreeSet<String>,
}

#[derive(Default)]
pub struct Runtime {
  /// By the name of the app that runs.
  gateways: Mutex<HashMap<String, Gateway>>,
  routes: Mutex<HashMap<String, RouteUse>>,
  listener: RwLock<Option<StateListener>>,
  /// Serialises attach and rebuild, which await between their steps.
  ops: tokio::sync::Mutex<()>,
}

impl Runtime {
  pub fn new() -> Self {
    Self::default()
  }

  /// Called with every state change of every gateway.
  pub fn set_listener(&self, listener: StateListener) {
    if let Ok(mut slot) = self.listener.write() {
      *slot = Some(listener);
    }
  }

  fn listener(&self) -> Option<StateListener> {
    self.listener.read().ok().and_then(|slot| slot.clone())
  }

  /// Give `user` a gateway on `route_id`, or move its gateway there. Answers
  /// the address of the gateway, which stays the same.
  pub async fn attach(
    &self,
    user: &str,
    route_id: &str,
    upstream: &Upstream,
    data_root: &Path,
  ) -> io::Result<String> {
    let _one_at_a_time = self.ops.lock().await;
    if let Some(gateway) = lock(&self.gateways).get(user) {
      let old_route = gateway.route_id();
      if old_route != route_id {
        let dialer = self.join_route(route_id, user, upstream, data_root);
        gateway.swap(route_id, dialer.clone());
        warm(gateway, route_id, dialer);
        self.leave_route(&old_route, user);
      }
      return Ok(gateway.url());
    }
    let dialer = self.join_route(route_id, user, upstream, data_root);
    let started = Gateway::start(user, route_id, dialer.clone(), self.listener()).await;
    let gateway = started.inspect_err(|_| self.leave_route(route_id, user))?;
    warm(&gateway, route_id, dialer);
    let url = gateway.url();
    lock(&self.gateways).insert(user.to_string(), gateway);
    Ok(url)
  }

  /// Close the gateway of `user`.
  pub fn detach(&self, user: &str) -> bool {
    let Some(gateway) = lock(&self.gateways).remove(user) else {
      return false;
    };
    let route_id = gateway.route_id();
    drop(gateway);
    self.leave_route(&route_id, user);
    true
  }

  /// Close every gateway and every route, for app exit. Returns the number
  /// of gateways closed.
  pub fn release_all(&self) -> usize {
    let gateways: Vec<Gateway> = lock(&self.gateways).drain().map(|(_, g)| g).collect();
    let count = gateways.len();
    drop(gateways);
    let routes: Vec<RouteUse> = lock(&self.routes).drain().map(|(_, used)| used).collect();
    for used in routes {
      used.dialer.close();
    }
    count
  }

  /// A check through the route passed: every gateway on it counts as working.
  pub fn mark_proven(&self, route_id: &str) {
    for gateway in lock(&self.gateways).values() {
      if gateway.route_id() == route_id {
        gateway.mark_proven();
      }
    }
  }

  /// The live dialer of a route, when something uses it.
  pub fn route_dialer(&self, route_id: &str) -> Option<Arc<RouteDialer>> {
    lock(&self.routes)
      .get(route_id)
      .map(|used| used.dialer.clone())
  }

  /// The route's settings changed: start a new dialer, move every gateway on
  /// the route to it, and close the old one.
  pub async fn rebuild(&self, route_id: &str, upstream: &Upstream, data_root: &Path) {
    let _one_at_a_time = self.ops.lock().await;
    let (old, new, users) = {
      let mut routes = lock(&self.routes);
      let Some(used) = routes.get_mut(route_id) else {
        return;
      };
      let new = Arc::new(RouteDialer::new(upstream.clone(), data_root));
      let old = std::mem::replace(&mut used.dialer, new.clone());
      (old, new, used.users.clone())
    };
    {
      let gateways = lock(&self.gateways);
      for gateway in users.iter().filter_map(|user| gateways.get(user)) {
        gateway.swap(route_id, new.clone());
        warm(gateway, route_id, new.clone());
      }
    }
    old.close();
  }

  fn join_route(
    &self,
    route_id: &str,
    user: &str,
    upstream: &Upstream,
    data_root: &Path,
  ) -> Arc<RouteDialer> {
    let mut routes = lock(&self.routes);
    let used = routes
      .entry(route_id.to_string())
      .or_insert_with(|| RouteUse {
        dialer: Arc::new(RouteDialer::new(upstream.clone(), data_root)),
        users: BTreeSet::new(),
      });
    used.users.insert(user.to_string());
    used.dialer.clone()
  }

  fn leave_route(&self, route_id: &str, user: &str) {
    let closing = {
      let mut routes = lock(&self.routes);
      let Some(used) = routes.get_mut(route_id) else {
        return;
      };
      used.users.remove(user);
      if used.users.is_empty() {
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
  use crate::egress::model::{RouteNow, RouteState};
  use crate::egress::testing;

  fn socks(port: u16) -> Upstream {
    Upstream::Socks5 {
      host: "127.0.0.1".into(),
      port,
      username: None,
      password: None,
    }
  }

  fn root() -> &'static Path {
    Path::new("/nonexistent")
  }

  #[tokio::test]
  async fn apps_on_one_route_share_its_dialer_until_the_last_leaves() {
    let runtime = Runtime::new();
    let proxy = testing::socks5(None).await;
    let up = socks(proxy.addr.port());
    let a = runtime.attach("a", "r1", &up, root()).await.expect("a");
    let b = runtime.attach("b", "r1", &up, root()).await.expect("b");
    assert_ne!(a, b, "each app has a gateway of its own");
    let shared = runtime.route_dialer("r1").expect("dialer");
    assert!(runtime.detach("a"));
    let still = runtime.route_dialer("r1").expect("b still uses it");
    assert!(Arc::ptr_eq(&shared, &still), "one dialer for both apps");
    assert!(runtime.detach("b"));
    assert!(runtime.route_dialer("r1").is_none());
    assert!(!runtime.detach("b"), "a second detach is harmless");
  }

  #[tokio::test]
  async fn moving_an_app_keeps_its_gateway_and_frees_the_old_route() {
    let runtime = Runtime::new();
    let one = socks(testing::socks5(None).await.addr.port());
    let two = socks(testing::socks5(None).await.addr.port());
    let before = runtime.attach("d", "r1", &one, root()).await.expect("new");
    let after = runtime.attach("d", "r2", &two, root()).await.expect("move");
    assert_eq!(before, after, "the app keeps its proxy");
    assert!(runtime.route_dialer("r1").is_none());
    assert!(runtime.route_dialer("r2").is_some());
    assert!(runtime.detach("d"));
    assert!(runtime.route_dialer("r2").is_none());
  }

  #[tokio::test]
  async fn an_engine_that_cannot_start_marks_the_gateway_failed_at_once() {
    let runtime = Runtime::new();
    let (sender, mut events) = tokio::sync::mpsc::unbounded_channel::<RouteNow>();
    runtime.set_listener(Arc::new(move |route| {
      let _ = sender.send(route);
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
      .attach("d", "wg", &wireguard, root())
      .await
      .expect("attach");
    let heard = tokio::time::timeout(Duration::from_secs(5), events.recv()).await;
    let now = heard.expect("in time").expect("an event");
    assert_eq!((now.user.as_str(), now.state), ("d", RouteState::Failed));
    assert!(now.error.is_some_and(|e| e.contains("WireGuard")));
    assert_eq!(runtime.release_all(), 1);
  }
}
