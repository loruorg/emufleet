//! The operations the commands and the local API call, and the hooks the
//! device lifecycle calls: launch, boot, stop, delete, app start and exit.

use super::check;
use super::events;
use super::guard::DnsThrough;
use super::guest;
use super::library::{self as store, LibraryFile, LibraryStore};
use super::model::{
  CoreProgress, CoreStatus, DeviceRoute, EgressError, EgressErrorKind, EgressLibrary, ExportFormat,
  ImportPreview, ImportResult, ProxyEntry, ProxyInput, ProxyProtocol, RouteCheck, RouteCoverage,
  RouteEntry, RouteState, TcpCoverage, UdpCoverage,
};
use super::runtime::RouteDialer;
use super::upstream::{Dialer, Upstream};
use super::{library, runtime};
use crate::console::{ConsoleTarget, Verb, pool};
use crate::device::{Device, DeviceStatus};
use crate::nettools::NetSettingsStore;
use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// A route a live device uses is checked again when its last check is older.
pub const CHECK_EVERY: Duration = Duration::from_secs(10 * 60);

fn data_root() -> PathBuf {
  crate::paths::config_dir()
}

// ---------------------------------------------------------------------------
// Library
// ---------------------------------------------------------------------------

pub fn library_view() -> EgressLibrary {
  library().read(LibraryFile::library)
}

pub async fn save_proxy(input: ProxyInput) -> Result<ProxyEntry, EgressError> {
  let (entry, changed) = library().update(|lib| lib.save_proxy(&input, &store::now()))?;
  if changed {
    let upstream = library().read(|lib| lib.find(&entry.id).map(|route| route.upstream()));
    if let Some(upstream) = upstream {
      runtime().rebuild(&entry.id, &upstream, &data_root()).await;
    }
  }
  events::changed();
  Ok(entry)
}

pub fn rename(
  id: &str,
  name: Option<&str>,
  tags: Option<&[String]>,
) -> Result<RouteEntry, EgressError> {
  let entry = library().update(|lib| lib.rename(id, name, tags, &store::now()))?;
  events::changed();
  Ok(entry)
}

/// Delete a route no known device uses. An assignment of a device that no
/// longer exists does not block it.
pub fn delete(
  id: &str,
  known_devices: &BTreeSet<String>,
  device_name: impl Fn(&str) -> String,
) -> Result<(), EgressError> {
  library().update(|lib| {
    lib
      .assignments
      .retain(|device, _| known_devices.contains(device));
    lib.delete(id, device_name)
  })?;
  events::changed();
  Ok(())
}

pub fn preview(text: &str, default_protocol: Option<ProxyProtocol>) -> ImportPreview {
  library().read(|lib| lib.preview(text, default_protocol.unwrap_or(ProxyProtocol::Http)))
}

/// Save the chosen import lines, and check each new route in the background.
pub fn commit(
  text: &str,
  lines: &[usize],
  default_protocol: Option<ProxyProtocol>,
) -> Result<ImportResult, EgressError> {
  let result = library().update(|lib| {
    Ok(lib.commit(
      text,
      lines,
      default_protocol.unwrap_or(ProxyProtocol::Http),
      &store::now(),
    ))
  })?;
  if result.added > 0 {
    events::changed();
    check_soon(result.ids.clone());
  }
  Ok(result)
}

pub fn export(ids: Option<&[String]>, format: ExportFormat) -> Result<String, EgressError> {
  library().read(|lib| lib.export(ids, format))
}

/// The longest file an import reads: larger is not a list of routes.
pub const IMPORT_FILE_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// The text of a file dropped on the import screen.
pub fn import_file(path: &std::path::Path) -> Result<String, EgressError> {
  let name = path.file_name().map_or_else(
    || path.display().to_string(),
    |name| name.to_string_lossy().into_owned(),
  );
  let meta = std::fs::metadata(path)
    .map_err(|e| EgressError::invalid(format!("{name} could not be read: {e}.")))?;
  if !meta.is_file() {
    return Err(EgressError::invalid(format!("{name} is not a file.")));
  }
  if meta.len() > IMPORT_FILE_MAX_BYTES {
    return Err(EgressError::invalid(format!(
      "{name} is larger than 4 MB, so it is not a list of routes."
    )));
  }
  let bytes = std::fs::read(path)
    .map_err(|e| EgressError::invalid(format!("{name} could not be read: {e}.")))?;
  Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Write the export to `path`, a file the user chose in a save dialog. It
/// holds passwords and keys, so it is readable by its owner only.
pub fn export_file(
  path: &std::path::Path,
  ids: Option<&[String]>,
  format: ExportFormat,
) -> Result<(), EgressError> {
  if !path.is_absolute() {
    return Err(EgressError::invalid(
      "The export needs an absolute file path.",
    ));
  }
  let text = export(ids, format)?;
  store::write_private(path, text.as_bytes())
    .map_err(|e| EgressError::storage(format!("Could not write {}: {e}", path.display())))
}

pub fn history(id: &str) -> Result<Vec<RouteCheck>, EgressError> {
  library().read(|lib| {
    lib.require(id)?;
    Ok(lib.history.get(id).cloned().unwrap_or_default())
  })
}

/// Check a route through its live dialer when a device uses it, else
/// through a dialer made for the check. `fleet` is every device record; the
/// live ones on this route get their guards again, because encrypted DNS
/// depends on the result. The result is written to disk a moment later,
/// with the other checks of a "Check all" run.
pub async fn check(id: &str, fleet: &[Device]) -> Result<RouteCheck, EgressError> {
  let upstream = library().read(|lib| lib.require(id).map(|route| route.upstream()))?;
  let result = match runtime().route_dialer(id) {
    Some(dialer) if dialer.upstream() == &upstream => check::run(dialer.as_ref()).await,
    _ => {
      let dialer = RouteDialer::new(upstream, &data_root());
      let result = check::run(&dialer).await;
      dialer.close();
      result
    }
  };
  library().update_soon(|lib| lib.record_check(id, &result));
  if result.ok {
    runtime().mark_proven(id);
  }
  events::changed();
  let assigned: BTreeSet<String> = library().read(|lib| lib.users_of(id).into_iter().collect());
  for device in fleet
    .iter()
    .filter(|d| d.status.is_active() && assigned.contains(&d.id))
  {
    guest::refresh(device.clone(), false);
  }
  Ok(result)
}

/// Routes with a background check running now.
fn checking() -> std::sync::MutexGuard<'static, HashSet<String>> {
  static CHECKING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
  CHECKING
    .get_or_init(Mutex::default)
    .lock()
    .unwrap_or_else(|p| p.into_inner())
}

/// Check routes in the background, one after another: after an import, an
/// assignment, a launch, and on the route timer. Encrypted DNS depends on a
/// passed check, so a route that was never checked leaves DNS on the host
/// resolver until one runs. A route already being checked is skipped.
pub(super) fn check_soon(ids: impl IntoIterator<Item = String>) {
  let ids: Vec<String> = {
    let mut running = checking();
    ids
      .into_iter()
      .filter(|id| running.insert(id.clone()))
      .collect()
  };
  if ids.is_empty() {
    return;
  }
  tauri::async_runtime::spawn(async move {
    for id in ids {
      if let Err(error) = check(&id, &events::fleet()).await {
        log::debug!("background check of route {id}: {error}");
      }
      checking().remove(&id);
    }
  });
}

/// Check the route in the background when its last check is old.
fn check_if_due(route_id: &str) {
  let due = library().read(|lib| {
    lib
      .find(route_id)
      .is_some_and(|route| route.check_due(CHECK_EVERY))
  });
  if due {
    check_soon([route_id.to_string()]);
  }
}

pub fn core_status() -> CoreStatus {
  let version = crate::tunnel::core_version(&data_root());
  CoreStatus {
    installed: version.is_some(),
    version,
    needed: library().read(LibraryFile::needs_core),
  }
}

pub async fn core_install() -> Result<CoreStatus, EgressError> {
  crate::tunnel::install_core(&data_root(), |received, total| {
    events::core_progress(CoreProgress { received, total });
  })
  .await
  .map_err(|e| EgressError::new(EgressErrorKind::Core, e.message))?;
  let status = core_status();
  events::changed();
  Ok(status)
}

// ---------------------------------------------------------------------------
// Devices
// ---------------------------------------------------------------------------

/// What a device's route is doing now.
pub fn device_route(device_id: &str) -> DeviceRoute {
  let assigned = library().read(|lib| {
    lib.assignments.get(device_id).map(|route_id| {
      (
        route_id.clone(),
        lib
          .find(route_id)
          .map_or(DnsThrough::Unchecked, |r| r.dns_through()),
      )
    })
  });
  let Some((route_id, dns)) = assigned else {
    return DeviceRoute::direct(device_id);
  };
  if let Some(live) = runtime().snapshot(device_id) {
    return live;
  }
  DeviceRoute {
    device_id: device_id.to_string(),
    route_id: Some(route_id),
    state: RouteState::Pending,
    coverage: RouteCoverage {
      tcp: TcpCoverage::Route,
      dns: dns.before_guard(),
      udp: UdpCoverage::NotYet,
    },
    error: None,
    bytes_up: 0,
    bytes_down: 0,
  }
}

/// The route assigned to a device, with what is needed to run it.
fn assigned_route(device_id: &str) -> Option<Result<(String, Upstream), EgressError>> {
  library().read(|lib| {
    let route_id = lib.assignments.get(device_id)?;
    Some(match lib.find(route_id) {
      Some(route) => Ok((route_id.clone(), route.upstream())),
      None => Err(EgressError::not_found()),
    })
  })
}

/// Console targets of a running device: its own instance and any fan-out
/// siblings.
fn console_targets(device: &Device) -> Vec<ConsoleTarget> {
  let adb_path = crate::sdk::detect_sdk().map(|sdk| crate::sdk::get_adb_path(&sdk));
  let mut targets = Vec::new();
  if device.status.is_active() && device.port != 0 {
    targets.push(ConsoleTarget {
      instance_id: device.instance_id.clone(),
      port: device.port,
      adb_path: adb_path.clone(),
    });
  }
  for record in crate::fleet::instances::list_for_device(&device.id) {
    if targets.iter().all(|t| t.instance_id != record.instance_id) {
      targets.push(ConsoleTarget {
        instance_id: record.instance_id,
        port: record.console_port,
        adb_path: adb_path.clone(),
      });
    }
  }
  targets
}

fn gateway_error(error: std::io::Error) -> EgressError {
  EgressError::new(
    EgressErrorKind::Unreachable,
    format!("The local gateway could not start: {error}."),
  )
}

/// Put a running device on its gateway: start it if needed, and point every
/// running instance at it.
async fn connect_running(
  device: &Device,
  route_id: &str,
  upstream: &Upstream,
) -> Result<(), EgressError> {
  let targets = console_targets(device);
  let instances: Vec<String> = targets.iter().map(|t| t.instance_id.clone()).collect();
  let attached = runtime()
    .attach(
      &device.id,
      &instances,
      route_id,
      upstream,
      None,
      &data_root(),
    )
    .await
    .map_err(gateway_error)?;
  if attached.created {
    let url = attached.proxy.render();
    for target in &targets {
      if let Err(error) = pool()
        .execute(target, &Verb::ProxySet { url: url.clone() })
        .await
      {
        runtime().mark_failed(
          &device.id,
          &format!("The emulator did not take the local gateway: {error}."),
        );
      }
    }
  }
  Ok(())
}

/// Assign a route to a device, or send it direct with `None`. A running
/// device changes at once.
pub async fn assign(device: &Device, route_id: Option<&str>) -> Result<DeviceRoute, EgressError> {
  let route = library().update(|lib| {
    let route = match route_id {
      None => None,
      Some(id) => Some((id.to_string(), lib.require(id)?.upstream())),
    };
    match route_id {
      Some(id) => lib.assignments.insert(device.id.clone(), id.to_string()),
      None => lib.assignments.remove(&device.id),
    };
    Ok(route)
  })?;
  events::changed();

  if device.status.is_active() && device.port != 0 {
    let was_routed = runtime().snapshot(&device.id).is_some();
    match &route {
      Some((route_id, upstream)) => connect_running(device, route_id, upstream).await?,
      None if was_routed => {
        for target in console_targets(device) {
          if let Err(error) = pool().execute(&target, &Verb::ProxyClear).await {
            log::warn!(
              "could not clear the proxy of {}: {error}",
              target.instance_id
            );
          }
        }
        runtime().detach(&device.id);
      }
      None => {}
    }
    guest::refresh(device.clone(), was_routed);
  }
  if let Some(route_id) = route_id {
    check_if_due(route_id);
  }
  let state = device_route(&device.id);
  events::device(&state);
  Ok(state)
}

/// The `-http-proxy` flags for a device about to start, after its gateway is
/// up. Empty for a direct device. An error stops the launch, so a device
/// with a route never starts without it.
///
/// The flags carry launch credentials for this instance only, because every
/// local user can read a command line. [`device_ready`] gives the instance
/// the live credentials on its console and revokes these.
pub async fn prepare_launch(device_id: &str, instance_id: &str) -> Result<Vec<String>, String> {
  let Some(route) = assigned_route(device_id) else {
    return Ok(Vec::new());
  };
  let (route_id, upstream) = route.map_err(|_| {
    "The device's route no longer exists. Assign another route or send the device direct."
      .to_string()
  })?;
  let attached = runtime()
    .attach(
      device_id,
      &[instance_id.to_string()],
      &route_id,
      &upstream,
      // A new gateway starts with TCP only; the guards come after boot. A
      // gateway that fan-out siblings already use keeps what it has.
      None,
      &data_root(),
    )
    .await
    .map_err(|e| {
      format!(
        "The device was not started: its route gateway could not start ({e}), and the device must \
         not go direct."
      )
    })?;
  let proxy = match runtime().launch_proxy(device_id, instance_id) {
    Some(Ok(proxy)) => proxy,
    Some(Err(e)) => {
      return Err(format!(
        "The device was not started: no credentials could be made for its route gateway ({e})."
      ));
    }
    None => attached.proxy,
  };
  check_if_due(&route_id);
  events::device(&device_route(device_id));
  Ok(proxy.launch_flags())
}

/// One instance of a device stopped. For `runtime::teardown`: synchronous
/// and idempotent.
pub fn release_instance(device_id: &str, instance_id: &str) -> bool {
  let released = runtime().release(device_id, instance_id);
  if released {
    events::device(&device_route(device_id));
  }
  released
}

/// Close every gateway and write the pending checks, for app exit.
pub fn release_all() -> usize {
  library().flush();
  runtime().release_all()
}

/// A device was deleted: drop its assignment and anything kept for it.
pub fn forget_device(device_id: &str) {
  runtime().detach(device_id);
  let changed = library().update(|lib| {
    let assigned = lib.assignments.remove(device_id).is_some();
    let backup = lib.dns_backups.remove(device_id).is_some();
    Ok(assigned || backup)
  });
  match changed {
    Ok(true) => events::changed(),
    Ok(false) => {}
    Err(e) => log::warn!("could not drop the route of deleted device {device_id}: {e}"),
  }
}

/// A device's guest answers on adb, finished its boot, rebooted, or loaded a
/// snapshot. Safe to call at each of those moments and more than once.
///
/// Puts the device on its gateway when it has none (an emulator adopted
/// after an app restart), moves each instance off its launch credentials,
/// and applies the guards, again until the boot is complete.
pub fn device_ready(device: Device) {
  let (routed, owed) = library().read(|lib| {
    (
      lib.assignments.contains_key(&device.id),
      lib.dns_backups.contains_key(&device.id),
    )
  });
  if !routed && !owed {
    return;
  }
  tauri::async_runtime::spawn(async move {
    resume(&device).await;
    hand_over(&device).await;
    guest::refresh(device, false);
  });
}

/// Give each instance still on its launch credentials the live ones on its
/// console, then revoke the launch credentials. An instance whose console
/// does not answer yet keeps them until the next call.
pub(super) async fn hand_over(device: &Device) {
  let pending = runtime().pending_launch(&device.id);
  if pending.is_empty() {
    return;
  }
  let Some(proxy) = runtime().proxy(&device.id) else {
    return;
  };
  let url = proxy.render();
  for target in console_targets(device)
    .into_iter()
    .filter(|target| pending.contains(&target.instance_id))
  {
    match pool()
      .execute(&target, &Verb::ProxySet { url: url.clone() })
      .await
    {
      Ok(_) => runtime().revoke_launch(&device.id, &target.instance_id),
      Err(error) => log::debug!(
        "{} keeps its launch credentials for now: {error}",
        target.instance_id
      ),
    }
  }
}

/// Devices adopted alive at app start. Their emulators still point at a
/// gateway that died with the last session, so their traffic is blocked
/// until they get a new one.
pub fn resume_adopted(devices: Vec<Device>) {
  for device in devices {
    if device.status == DeviceStatus::Running {
      device_ready(device);
    } else if assigned_route(&device.id).is_some() {
      tauri::async_runtime::spawn(async move { resume(&device).await });
    }
  }
}

async fn resume(device: &Device) {
  if runtime().snapshot(&device.id).is_some() {
    return;
  }
  let Some(Ok((route_id, upstream))) = assigned_route(&device.id) else {
    return;
  };
  if let Err(error) = connect_running(device, &route_id, &upstream).await {
    log::warn!(
      "could not put {} back on its route: {error}",
      device.display_name
    );
  }
  events::device(&device_route(&device.id));
}

/// What `launch_settings` shows about the route.
pub struct LaunchRoute {
  pub name: String,
  /// The gateway URL with its password removed, while it runs.
  pub gateway: Option<String>,
}

pub fn launch_route(device_id: &str) -> Option<LaunchRoute> {
  let name = library().read(|lib| {
    let route_id = lib.assignments.get(device_id)?;
    Some(
      lib
        .find(route_id)
        .map_or_else(|| "a deleted route".to_string(), |r| r.name().to_string()),
    )
  })?;
  Some(LaunchRoute {
    name,
    gateway: runtime().proxy(device_id).map(|proxy| proxy.redacted()),
  })
}

// ---------------------------------------------------------------------------
// Legacy per-device proxy
// ---------------------------------------------------------------------------

/// Move each proxy saved the old way, one HTTP proxy per device in
/// `network.json`, into the library and assign it to its device. The old
/// field is cleared only once the library is saved.
pub fn migrate_legacy(known_devices: &BTreeSet<String>) {
  match migrate_from(library(), crate::nettools::settings(), known_devices) {
    Ok(0) => {}
    Ok(moved) => log::info!("moved {moved} saved device proxy setting(s) into the routes"),
    Err(e) => log::warn!("could not move the saved device proxies into the routes: {e}"),
  }
}

pub fn migrate_from(
  store: &LibraryStore,
  net: &NetSettingsStore,
  known_devices: &BTreeSet<String>,
) -> Result<usize, EgressError> {
  let legacy = net.legacy_proxies();
  if legacy.is_empty() {
    return Ok(0);
  }
  let moved = store.update(|lib| {
    let now = store::now();
    let mut moved = Vec::new();
    for (device_id, proxy) in &legacy {
      match lib.adopt_http(
        &proxy.host,
        proxy.port,
        proxy.username.as_deref(),
        proxy.password.as_deref(),
        &now,
      ) {
        Ok(route_id) => {
          if known_devices.contains(device_id) {
            lib.assignments.entry(device_id.clone()).or_insert(route_id);
          }
          moved.push(device_id.clone());
        }
        Err(e) => log::warn!("the saved proxy of device {device_id} was not moved: {e}"),
      }
    }
    Ok(moved)
  })?;
  for device_id in &moved {
    if let Err(e) = net.clear_legacy_proxy(device_id) {
      log::warn!("could not clear the old proxy setting of {device_id}: {e}");
    }
  }
  Ok(moved.len())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::nettools::proxy::ProxyConfig;

  #[test]
  fn legacy_proxies_move_into_the_library_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let net = NetSettingsStore::new(dir.path().join("network.json"));
    for (device, host) in [("d1", "10.0.0.9"), ("d2", "10.0.0.9"), ("gone", "10.0.0.7")] {
      net
        .update(device, |settings| {
          settings.proxy = Some(ProxyConfig {
            host: host.into(),
            port: 3128,
            username: Some("bob".into()),
            password: Some("hunter2".into()),
          });
        })
        .expect("legacy");
    }
    let store = LibraryStore::open(dir.path().join(store::LIBRARY_FILE));
    let known: BTreeSet<String> = ["d1".to_string(), "d2".to_string()].into();
    assert_eq!(migrate_from(&store, &net, &known).expect("migrate"), 3);
    store.read(|lib| {
      assert_eq!(lib.proxies.len(), 2, "the shared proxy is saved once");
      assert_eq!(lib.assignments.len(), 2);
      assert_eq!(lib.assignments["d1"], lib.assignments["d2"]);
      let route = lib.find(&lib.assignments["d1"]).expect("route");
      assert!(matches!(
        route.upstream(),
        Upstream::Http { tls: false, password: Some(p), .. } if p == "hunter2"
      ));
    });
    assert!(net.legacy_proxies().is_empty());
    let settings = dir.path().join("network.json");
    assert!(
      !crate::store::atomic_json::backup_path(&settings).exists(),
      "no copy keeps the old password"
    );
    #[cfg(unix)]
    {
      use std::os::unix::fs::PermissionsExt;
      let mode = std::fs::metadata(&settings)
        .expect("file")
        .permissions()
        .mode();
      assert_eq!(mode & 0o777, 0o600);
    }
    assert_eq!(migrate_from(&store, &net, &known).expect("again"), 0);
  }
}
