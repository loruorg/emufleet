//! The device poll.
//!
//! One task polls each second. A tick costs this much for each device:
//!
//! - a booting or not responding device: one `adb shell` with the three boot
//!   questions (see [`crate::emulator::BOOT_PROBE_SCRIPT`]);
//! - a running device: no process. The process handle says whether the
//!   emulator lives, the adb server socket says whether the guest is there,
//!   and an adopted emulator with no handle is asked through its pooled
//!   console.
//!
//! An emulator that exits is seen at the next tick from its exit code, and
//! the last error lines of its log become the error the UI shows. A
//! `device-status` event goes out only when something the UI shows changed.
//!
//! Every lock is taken and released inside a plain synchronous function. A
//! `std::sync::MutexGuard` held across an `.await` makes the future `!Send` and
//! the task unspawnable.

use crate::device::{Device, DeviceStatus, DeviceStore};
use crate::emulator::{EmulatorBootStatus, EmulatorStore, Exited};
use crate::lifecycle::resume;
use crate::runtime::adb_server::{self, Transport};
use crate::runtime::supervisor::{self, BOOT_DEADLINE, Observation};
use crate::runtime::{output, port_pool};
use crate::sdk;
use chrono::Utc;
use futures_util::future::join_all;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Notify;

/// Gap between the end of one tick and the start of the next. Measured from the
/// end, so a slow tick can never overlap the one after it.
pub const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// How long a tick will wait for launch reconciliation before running anyway.
pub const RECONCILE_WAIT: Duration = Duration::from_secs(90);

/// Event name the frontend subscribes to.
pub const EVENT_DEVICE_STATUS: &str = "device-status";

/// How long after a guest restart a still-online transport is not trusted.
/// `adb reboot` returns before the guest goes down, so for a moment the old
/// boot still answers "ready".
pub const RESTART_SETTLE: Duration = Duration::from_secs(30);

/// The least time between two tries to start a missing adb server.
const SERVER_RESTART_GAP: Duration = Duration::from_secs(10);

/// Deadline for the console ping of an adopted emulator.
const CONSOLE_PING_TIMEOUT: Duration = Duration::from_secs(2);

/// Opens exactly once, when launch reconciliation has finished.
#[derive(Debug, Default)]
pub struct ReconcileGate {
  opened: AtomicBool,
  notify: Notify,
}

impl ReconcileGate {
  pub fn open(&self) {
    self.opened.store(true, Ordering::SeqCst);
    self.notify.notify_waiters();
  }

  pub fn is_open(&self) -> bool {
    self.opened.load(Ordering::SeqCst)
  }

  /// Resolve once the gate is open. The `notified()` future is created before
  /// the flag is read, so an `open` between the two cannot be missed.
  pub async fn wait(&self) {
    loop {
      let notified = self.notify.notified();
      if self.is_open() {
        return;
      }
      notified.await;
    }
  }
}

/// Cross-task state the poll owns.
///
/// Managed by the app, so both the background loop and the manual refresh
/// command share one gate, one tick lock and one set of counters.
#[derive(Debug, Default)]
pub struct WatcherState {
  gate: ReconcileGate,
  /// Ticks run one at a time. Two overlapping ticks settle the same device
  /// from two different snapshots.
  tick: tokio::sync::Mutex<()>,
  /// Consecutive ticks without an answer, per device id.
  misses: Mutex<HashMap<String, u32>>,
  /// Devices whose adb transport has answered in the current boot.
  transport_seen: Mutex<HashSet<String>>,
  /// Devices whose guest was told to restart, and when.
  restarting: Mutex<HashMap<String, Instant>>,
  /// The last event sent for each device, so an unchanged state is not sent
  /// again.
  last_sent: Mutex<HashMap<String, DeviceStatusEvent>>,
  /// When the watcher last tried to start a missing adb server.
  server_started_at: Mutex<Option<Instant>>,
}

impl WatcherState {
  /// Called once, when reconciliation has finished.
  pub fn mark_reconciled(&self) {
    self.gate.open();
  }

  async fn wait_until_reconciled(&self) {
    if self.gate.is_open() {
      return;
    }
    if tokio::time::timeout(RECONCILE_WAIT, self.gate.wait())
      .await
      .is_err()
    {
      log::warn!(
        "launch reconciliation has not finished after {RECONCILE_WAIT:?}; polling without it"
      );
    }
  }

  /// Record one tick and return the current run of misses, this one
  /// included. An answer resets the run to zero.
  fn record_probe(&self, id: &str, answered: bool) -> u32 {
    let Ok(mut misses) = self.misses.lock() else {
      return 1;
    };
    if answered {
      misses.remove(id);
      return 0;
    }
    let run = misses.entry(id.to_string()).or_insert(0);
    *run = run.saturating_add(1);
    *run
  }

  /// True the first time a device's transport answers in a boot.
  fn first_transport(&self, id: &str) -> bool {
    self
      .transport_seen
      .lock()
      .map(|mut seen| seen.insert(id.to_string()))
      .unwrap_or(false)
  }

  /// Hold a device's "ready" until its guest has gone down once.
  pub fn begin_restart(&self, id: &str) {
    if let Ok(mut restarting) = self.restarting.lock() {
      restarting.insert(id.to_string(), Instant::now());
    }
    if let Ok(mut seen) = self.transport_seen.lock() {
      seen.remove(id);
    }
  }

  /// True while a restarted guest has not yet gone down. Ends when the
  /// transport is lost or [`RESTART_SETTLE`] has passed.
  fn restart_pending(&self, id: &str, transport_online: bool) -> bool {
    let Ok(mut restarting) = self.restarting.lock() else {
      return false;
    };
    match restarting.get(id) {
      Some(since) if transport_online && since.elapsed() < RESTART_SETTLE => true,
      Some(_) => {
        restarting.remove(id);
        false
      }
      None => false,
    }
  }

  /// True when the event differs from the last one sent for that device.
  fn changed(&self, event: &DeviceStatusEvent) -> bool {
    let Ok(mut sent) = self.last_sent.lock() else {
      return true;
    };
    if sent.get(&event.id) == Some(event) {
      return false;
    }
    sent.insert(event.id.clone(), event.clone());
    true
  }

  fn may_start_server(&self) -> bool {
    let Ok(mut last) = self.server_started_at.lock() else {
      return false;
    };
    if last.is_some_and(|at| at.elapsed() < SERVER_RESTART_GAP) {
      return false;
    }
    *last = Some(Instant::now());
    true
  }

  fn forget(&self, id: &str) {
    if let Ok(mut misses) = self.misses.lock() {
      misses.remove(id);
    }
    if let Ok(mut seen) = self.transport_seen.lock() {
      seen.remove(id);
    }
    if let Ok(mut restarting) = self.restarting.lock() {
      restarting.remove(id);
    }
  }
}

/// One device's state, pushed to the UI.
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub struct DeviceStatusEvent {
  pub id: String,
  pub status: DeviceStatus,
  pub port: u16,
  /// The reason for `error` or `not_responding`.
  pub error_message: Option<String>,
  /// The full boot probe. `None` when the device is not being probed at all
  /// (no port, or stopped).
  pub boot: Option<EmulatorBootStatus>,
  /// Which boot barrier is still unmet, if any: `unauthorized`, `transport`,
  /// `system_boot`, `boot_animation` or `package_manager`.
  pub stalled_at: Option<String>,
}

impl DeviceStatusEvent {
  /// Build the event for a device whose probe has just come back.
  pub fn new(device: &Device, status: DeviceStatus, boot: Option<EmulatorBootStatus>) -> Self {
    Self {
      id: device.id.clone(),
      status,
      port: if status.is_active() { device.port } else { 0 },
      error_message: device.error_message.clone(),
      stalled_at: boot
        .as_ref()
        .and_then(EmulatorBootStatus::stalled_at)
        .map(str::to_string),
      boot,
    }
  }
}

/// Start the poll. Call it once, from `.setup()`.
pub fn spawn(app: AppHandle) {
  tauri::async_runtime::spawn(async move {
    loop {
      run_tick(&app).await;
      tokio::time::sleep(POLL_INTERVAL).await;
    }
  });
}

/// What the tick learned about one device before it settles it.
struct Observed {
  device: Device,
  boot: EmulatorBootStatus,
  reachable: bool,
}

/// One pass: settle exits, probe every active device, apply the transitions,
/// emit what changed. Returns every event of the pass, which is what the
/// manual refresh path reuses.
pub async fn run_tick(app: &AppHandle) -> Vec<DeviceStatusEvent> {
  let state = app.try_state::<WatcherState>();
  if let Some(state) = state.as_ref() {
    state.wait_until_reconciled().await;
  }
  let _one_tick_at_a_time = match state.as_ref() {
    Some(state) => Some(state.tick.lock().await),
    None => None,
  };

  // Exits first: the exit code and the log say more than any probe.
  let exited = reap_exited_children(app);
  let mut events = if exited.is_empty() {
    Vec::new()
  } else {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || settle_exits(&app, &exited))
      .await
      .unwrap_or_default()
  };

  let pending = active_devices(app);
  trim_logs(&pending);
  if pending.is_empty() {
    emit_changed(app, &events);
    return events;
  }
  let Some(sdk_path) = sdk::detect_sdk() else {
    // No SDK means nothing can be running. Do not leave records mid-flight.
    let handle = app.clone();
    events.extend(
      tauri::async_runtime::spawn_blocking(move || settle_without_sdk(&handle, &pending))
        .await
        .unwrap_or_default(),
    );
    emit_changed(app, &events);
    return events;
  };

  let transports = adb_server::transports().await;
  if transports.is_none() {
    restart_server(app, &sdk_path).await;
  }
  let observed = observe_all(app, &sdk_path, pending, transports.as_ref()).await;
  // On a blocking worker. For a device that went away, `settle` runs
  // `runtime::teardown::for_device`, which joins threads, and that must end
  // before `settle_one` gives the console port back to the pool.
  events.extend({
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || settle(&app, observed))
      .await
      .unwrap_or_default()
  });
  emit_changed(app, &events);
  events
}

/// Probe one device on demand, for a user-initiated refresh.
///
/// Behind the same gate and the same lock as a full tick: this settles a record
/// too, so it must not run beside launch reconciliation or beside the poll.
pub async fn probe_device(app: &AppHandle, id: &str) -> Option<DeviceStatusEvent> {
  let state = app.try_state::<WatcherState>();
  if let Some(state) = state.as_ref() {
    state.wait_until_reconciled().await;
  }
  let _one_tick_at_a_time = match state.as_ref() {
    Some(state) => Some(state.tick.lock().await),
    None => None,
  };

  let device = app.try_state::<DeviceStore>()?.get(id)?;
  if !device.status.is_active() || device.port == 0 {
    return Some(DeviceStatusEvent::new(&device, device.status, None));
  }
  let sdk_path = sdk::detect_sdk()?;
  let transports = adb_server::transports().await;
  let observed = observe_all(app, &sdk_path, vec![device], transports.as_ref()).await;
  let events = {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || settle(&app, observed))
      .await
      .ok()?
  };
  emit_changed(app, &events);
  events.into_iter().next()
}

/// Ask every device at once.
async fn observe_all(
  app: &AppHandle,
  sdk_path: &Path,
  devices: Vec<Device>,
  transports: Option<&HashMap<String, Transport>>,
) -> Vec<Observed> {
  let emulator = app.try_state::<EmulatorStore>();
  join_all(devices.into_iter().map(|device| {
    let serial = port_pool::serial_for(device.port);
    let transport = transports.and_then(|all| all.get(&serial)).cloned();
    let process = emulator
      .as_ref()
      .and_then(|store| store.child_exited(&device.instance_id))
      .map(|exited| !exited);
    async move {
      if device.status == DeviceStatus::Booting {
        resume::look(&device).await;
      }
      let boot = match device.status {
        // A running guest is not asked its boot questions again: the
        // transport alone says whether it is still there.
        DeviceStatus::Running => match &transport {
          Some(Transport::Device) => ready_status(serial),
          other => EmulatorBootStatus::from_transport(serial, other.as_ref(), None),
        },
        _ => EmulatorStore::boot_status_on(sdk_path, serial, transport.as_ref()).await,
      };
      let reachable = match process {
        Some(alive) => alive,
        // No handle: an emulator adopted at launch. Its console answers for
        // it when adb does not.
        None => transport.is_some() || console_answers(&device).await,
      };
      Observed {
        device,
        boot,
        reachable,
      }
    }
  }))
  .await
}

/// The boot report of a guest that finished its boot.
fn ready_status(serial: String) -> EmulatorBootStatus {
  EmulatorBootStatus {
    serial,
    unauthorized: false,
    transport_online: true,
    system_boot_completed: true,
    boot_animation_stopped: true,
    package_manager_ready: true,
  }
}

/// Ping an adopted emulator through the pooled console. No adb fallback, so
/// no process is started.
async fn console_answers(device: &Device) -> bool {
  let target = crate::console::ConsoleTarget {
    instance_id: device.instance_id.clone(),
    port: device.port,
    adb_path: None,
  };
  crate::console::pool()
    .execute_with(&target, &crate::console::Verb::Ping, CONSOLE_PING_TIMEOUT)
    .await
    .is_ok()
}

/// Start EmuFleet's adb server again when it is gone, at most once each
/// [`SERVER_RESTART_GAP`]. The emulators register with it again on their own.
async fn restart_server(app: &AppHandle, sdk_path: &Path) {
  let allowed = app
    .try_state::<WatcherState>()
    .is_some_and(|state| state.may_start_server());
  if !allowed {
    return;
  }
  if let Err(error) = adb_server::ensure_running(sdk_path).await {
    log::warn!("{error}");
  }
}

/// Emit one device's currently recorded state.
///
/// For the changes that happen outside the poll: a start, a stop, a restart,
/// or launch reconciliation. Always sent.
pub fn emit_recorded_status(app: &AppHandle, id: &str) {
  let Some(devices) = app.try_state::<DeviceStore>() else {
    return;
  };
  let Some(device) = devices.get(id) else {
    return;
  };
  let event = DeviceStatusEvent::new(&device, device.status, None);
  if let Some(state) = app.try_state::<WatcherState>() {
    state.changed(&event);
  }
  emit(app, &event);
}

/// Emit the current state of every device a reconciliation pass touched.
pub fn emit_reconcile_report(app: &AppHandle, report: &supervisor::ReconcileReport) {
  for id in report
    .adopted
    .iter()
    .chain(&report.released)
    .chain(&report.ports_cleared)
  {
    emit_recorded_status(app, id);
  }
}

/// Devices worth probing. A device that is stopping belongs to the stop path.
fn active_devices(app: &AppHandle) -> Vec<Device> {
  let Some(devices) = app.try_state::<DeviceStore>() else {
    return Vec::new();
  };
  devices
    .list()
    .into_iter()
    .filter(|device| {
      device.status.is_active() && device.status != DeviceStatus::Stopping && device.port != 0
    })
    .collect()
}

/// Keep each running device's emulator log inside its size limit.
fn trim_logs(devices: &[Device]) {
  for device in devices {
    if let Err(error) = output::trim_if_large(&output::device_log(&device.id)) {
      log::debug!("could not trim the emulator log of {}: {error}", device.id);
    }
  }
}

fn reap_exited_children(app: &AppHandle) -> Vec<Exited> {
  app
    .try_state::<EmulatorStore>()
    .map(|emulator| emulator.reap_finished())
    .unwrap_or_default()
}

/// Settle every emulator that exited on its own.
///
/// A device's own emulator: a clean exit of a running device (the window was
/// closed, the guest was shut down) is a stop; any other exit is an error that
/// carries the last error lines of the log. A read-only fan-out instance is
/// taken out of the instance list.
fn settle_exits(app: &AppHandle, exited: &[Exited]) -> Vec<DeviceStatusEvent> {
  let Some(devices) = app.try_state::<DeviceStore>() else {
    return Vec::new();
  };
  let mut events = Vec::new();
  for exit in exited {
    log::info!(
      "emulator process {} exited with {:?}",
      exit.instance_id,
      exit.code
    );
    let owner = devices
      .list()
      .into_iter()
      .find(|device| device.instance_id == exit.instance_id && device.status.is_active());
    match owner {
      Some(device) => {
        if let Some(event) = settle_exit(app, &devices, &device, exit) {
          events.push(event);
        }
      }
      None => crate::lifecycle::stop::instance_exited(app, &exit.instance_id),
    }
  }
  events
}

fn settle_exit(
  app: &AppHandle,
  devices: &DeviceStore,
  device: &Device,
  exit: &Exited,
) -> Option<DeviceStatusEvent> {
  // A stop in progress waits for this exit and records it itself.
  if device.status == DeviceStatus::Stopping {
    return None;
  }
  let transition = if device.status == DeviceStatus::Running && exit.code == Some(0) {
    supervisor::Transition::ToStopped
  } else {
    let lines = output::last_error_lines(&output::device_log(&device.id));
    supervisor::Transition::ToError(output::exit_message(exit.code, &lines))
  };
  let applied = supervisor::apply(devices, supervisor::Snapshot::of(device), &transition);
  if let Some(port) = applied.and_then(|settled| settled.released_port) {
    release_port(app, port);
  }
  forget_probe_history(app, &device.id);
  forget_instance(app, &device.instance_id);
  let settled = devices.get(&device.id)?;
  Some(DeviceStatusEvent::new(&settled, settled.status, None))
}

/// A device started by a fan-out is in the instance list too. When its
/// emulator goes away on its own, the entry goes with it; left there, a later
/// start, wipe or fan-out reads it as still running.
fn forget_instance(app: &AppHandle, instance_id: &str) {
  if let Some(record) = crate::fleet::instances::forget(instance_id) {
    crate::fleet::instances::announce(Some(app), &record, false);
  }
}

/// Apply one observation and return the event to publish, or `None` when the
/// record has gone away since the tick snapshotted it.
fn settle_one(app: &AppHandle, observed: Observed) -> Option<DeviceStatusEvent> {
  let Observed {
    device,
    mut boot,
    reachable,
  } = observed;
  let Some(devices) = app.try_state::<DeviceStore>() else {
    return Some(DeviceStatusEvent::new(&device, device.status, Some(boot)));
  };
  let state = app.try_state::<WatcherState>();

  // A guest told to restart still answers "ready" for a moment. Until it has
  // gone down once, its old boot does not count.
  if state
    .as_ref()
    .is_some_and(|state| state.restart_pending(&device.id, boot.transport_online))
  {
    boot.package_manager_ready = false;
  }

  let answered = match device.status {
    DeviceStatus::Running => boot.transport_online,
    _ => reachable,
  };
  let misses = state
    .as_ref()
    .map(|state| state.record_probe(&device.id, answered))
    .unwrap_or(1);

  if device.status == DeviceStatus::Booting
    && boot.transport_online
    && state
      .as_ref()
      .is_some_and(|state| state.first_transport(&device.id))
  {
    transport_online(app, &devices, &device);
  }

  let observation = Observation {
    status: device.status,
    boot: boot.clone(),
    reachable,
    misses,
    age: supervisor::boot_age(device.boot_started_at.as_deref(), Utc::now()),
    resumed_for: match device.status {
      DeviceStatus::Booting => resume::loaded_for(&device.id),
      _ => None,
    },
  };
  let transition = supervisor::decide(&observation, BOOT_DEADLINE);
  if transition == supervisor::Transition::ToColdStart {
    tauri::async_runtime::spawn(resume::start_cold(app.clone(), device.clone()));
  }
  // Every write is conditional on the record still being the one this decision
  // was made from: a stop, a start or a delete may have landed in between.
  let applied = supervisor::apply(&devices, supervisor::Snapshot::of(&device), &transition);
  if let Some(port) = applied.and_then(|settled| settled.released_port) {
    release_port(app, port);
  }
  if applied.is_some() {
    match transition {
      supervisor::Transition::ToRunning => {
        resume::end(&device.id);
        if let Some(ready) = devices.get(&device.id) {
          if let Some(settings) = app.try_state::<crate::devsettings::SettingsStore>() {
            crate::devsettings::boot::device_ready(ready.clone(), settings.get(&ready.id).boot);
          }
          crate::folder::device_ready(app, &ready);
          crate::egress::device_ready(ready);
        }
      }
      supervisor::Transition::ToBooting => {
        // A new boot: the transport hook runs again when adb answers.
        if let Some(state) = state.as_ref()
          && let Ok(mut seen) = state.transport_seen.lock()
        {
          seen.remove(&device.id);
        }
      }
      _ => {}
    }
  }

  // Re-read so the event carries the message the transition just wrote, and
  // so a record deleted mid-tick produces no event at all.
  let settled = devices.get(&device.id)?;
  if !settled.status.is_active() {
    forget_probe_history(app, &device.id);
    forget_instance(app, &device.instance_id);
  }
  let status = settled.status;
  Some(DeviceStatusEvent::new(&settled, status, Some(boot)))
}

/// The first time adb answers in a boot. The emulator has taken its launch
/// flags by now, so a one-shot wipe is done and the locale is applied; and the
/// route guards can go on before the boot ends.
fn transport_online(app: &AppHandle, devices: &DeviceStore, device: &Device) {
  let locale = app
    .try_state::<crate::devsettings::SettingsStore>()
    .and_then(|settings| settings.get(&device.id).locale);
  // A read-only run took no wipe and keeps nothing it changes.
  let result = devices.mutate(&device.id, |stored| {
    if stored.read_only {
      return;
    }
    stored.pending_wipe = false;
    if locale.is_some() {
      stored.applied_locale = locale;
    }
  });
  if let Err(error) = result {
    log::warn!("could not record the launch of {}: {error}", device.id);
  }
  if let Some(current) = devices.get(&device.id) {
    crate::egress::device_ready(current);
  }
}

fn settle(app: &AppHandle, observed: Vec<Observed>) -> Vec<DeviceStatusEvent> {
  observed
    .into_iter()
    .filter_map(|observed| settle_one(app, observed))
    .collect()
}

/// With no SDK there is nothing to probe and nothing can be running. Records
/// are settled as stopped rather than left in `Booting` forever: without the
/// emulator binary the answer is not "it did not reply", it is "it cannot
/// exist".
fn settle_without_sdk(app: &AppHandle, devices: &[Device]) -> Vec<DeviceStatusEvent> {
  let Some(store) = app.try_state::<DeviceStore>() else {
    return Vec::new();
  };
  devices
    .iter()
    .filter_map(|device| {
      let applied = supervisor::apply(
        &store,
        supervisor::Snapshot::of(device),
        &supervisor::Transition::ToStopped,
      );
      if let Some(port) = applied.and_then(|settled| settled.released_port) {
        release_port(app, port);
      }
      forget_probe_history(app, &device.id);
      let settled = store.get(&device.id)?;
      Some(DeviceStatusEvent::new(&settled, settled.status, None))
    })
    .collect()
}

/// Drop a device's counters.
///
/// Called whenever the device's lifecycle restarts (a start, a stop), so a
/// failure run left over from a previous session cannot combine with the first
/// failure of the next one.
pub fn forget_probe_history(app: &AppHandle, id: &str) {
  resume::end(id);
  if let Some(state) = app.try_state::<WatcherState>() {
    state.forget(id);
  }
}

/// Mark a device as restarting its guest. See [`WatcherState::begin_restart`].
pub fn begin_restart(app: &AppHandle, id: &str) {
  // The new boot is a full one, whatever the last one was.
  resume::end(id);
  if let Some(state) = app.try_state::<WatcherState>() {
    state.begin_restart(id);
  }
}

fn release_port(app: &AppHandle, port: u16) {
  if let Some(emulator) = app.try_state::<EmulatorStore>() {
    emulator.ports.release(port);
  }
}

fn emit(app: &AppHandle, event: &DeviceStatusEvent) {
  if let Err(e) = app.emit(EVENT_DEVICE_STATUS, event) {
    log::warn!("could not emit {EVENT_DEVICE_STATUS} for {}: {e}", event.id);
  }
}

/// Emit only the events that differ from the last one sent for that device.
fn emit_changed(app: &AppHandle, events: &[DeviceStatusEvent]) {
  let state = app.try_state::<WatcherState>();
  for event in events {
    if state.as_ref().is_none_or(|state| state.changed(event)) {
      emit(app, event);
    }
  }
}

#[cfg(test)]
mod tests {
  use super::{DeviceStatusEvent, EVENT_DEVICE_STATUS, POLL_INTERVAL, WatcherState};
  use crate::device::{Device, DeviceStatus};
  use crate::emulator::EmulatorBootStatus;
  use std::time::Duration;

  fn device() -> Device {
    Device {
      id: "a".to_string(),
      display_name: "Device a".to_string(),
      avd_name: "emufleet_a".to_string(),
      preset_id: "google-pixel-8-2023".to_string(),
      api_level: 34,
      abi: "arm64-v8a".to_string(),
      tag: "google_apis".to_string(),
      status: DeviceStatus::Booting,
      port: 5554,
      created_at: "2026-05-18T00:00:00Z".to_string(),
      instance_id: "instance-a".to_string(),
      boot_started_at: Some("2026-08-29T00:00:00Z".to_string()),
      ..Device::default()
    }
  }

  fn booting_probe() -> EmulatorBootStatus {
    EmulatorBootStatus {
      serial: "emulator-5554".to_string(),
      unauthorized: false,
      transport_online: true,
      system_boot_completed: false,
      boot_animation_stopped: false,
      package_manager_ready: false,
    }
  }

  #[test]
  fn the_event_name_is_the_one_the_ui_subscribes_to() {
    assert_eq!(EVENT_DEVICE_STATUS, "device-status");
    assert_eq!(POLL_INTERVAL, Duration::from_secs(1));
  }

  #[test]
  fn an_event_carries_the_whole_probe_not_a_boolean() {
    let event = DeviceStatusEvent::new(&device(), DeviceStatus::Booting, Some(booting_probe()));
    assert_eq!(event.id, "a");
    assert_eq!(event.status, DeviceStatus::Booting);
    assert_eq!(event.port, 5554);
    assert_eq!(event.stalled_at.as_deref(), Some("system_boot"));
    let boot = event.boot.expect("the probe travels with the event");
    assert!(boot.transport_online);
    assert!(!boot.package_manager_ready);
  }

  #[test]
  fn a_settled_device_reports_no_port() {
    let mut errored = device();
    errored.error_message = Some("boot timed out".to_string());
    let event = DeviceStatusEvent::new(&errored, DeviceStatus::Error, None);
    assert_eq!(event.port, 0, "a device that is not active owns no port");
    assert_eq!(event.error_message.as_deref(), Some("boot timed out"));
    assert_eq!(event.stalled_at, None);
    assert!(event.boot.is_none());
  }

  #[test]
  fn a_not_responding_device_keeps_its_port_and_reason() {
    let mut stuck = device();
    stuck.error_message = Some("still running".to_string());
    let event = DeviceStatusEvent::new(&stuck, DeviceStatus::NotResponding, None);
    assert_eq!(event.port, 5554);
    assert_eq!(event.error_message.as_deref(), Some("still running"));
  }

  #[test]
  fn a_ready_device_reports_no_stall() {
    let event = DeviceStatusEvent::new(
      &device(),
      DeviceStatus::Running,
      Some(super::ready_status("emulator-5554".to_string())),
    );
    assert_eq!(event.stalled_at, None);
    assert_eq!(event.status, DeviceStatus::Running);
  }

  /// A tick must not run beside launch reconciliation: an unreconciled record
  /// still names its old console port, and the probe never asks whose it is.
  #[tokio::test]
  async fn a_tick_waits_for_reconciliation_and_then_stops_waiting() {
    let state = WatcherState::default();
    assert!(
      tokio::time::timeout(Duration::from_millis(120), state.gate.wait())
        .await
        .is_err(),
      "a closed gate must hold the caller"
    );

    state.mark_reconciled();
    assert!(state.gate.is_open());
    tokio::time::timeout(Duration::from_millis(500), state.gate.wait())
      .await
      .expect("an open gate must let every waiter through");

    let late = WatcherState::default();
    let waiter = async {
      late.gate.wait().await;
    };
    let opener = async {
      tokio::time::sleep(Duration::from_millis(20)).await;
      late.mark_reconciled();
    };
    tokio::time::timeout(Duration::from_secs(2), async {
      tokio::join!(waiter, opener);
    })
    .await
    .expect("the waiter must be woken by the open");
  }

  #[test]
  fn a_probe_run_counts_up_and_an_answer_clears_it() {
    let state = WatcherState::default();
    assert_eq!(state.record_probe("a", false), 1);
    assert_eq!(state.record_probe("a", false), 2);
    assert_eq!(state.record_probe("b", false), 1, "counted per device");
    assert_eq!(state.record_probe("a", true), 0, "an answer resets");
    assert_eq!(state.record_probe("a", false), 1, "and starts over");
    state.forget("a");
    assert_eq!(state.record_probe("a", false), 1);
    assert_eq!(state.record_probe("b", false), 2, "b was left alone");
  }

  #[test]
  fn an_unchanged_event_is_sent_once() {
    let state = WatcherState::default();
    let event = DeviceStatusEvent::new(&device(), DeviceStatus::Booting, Some(booting_probe()));
    assert!(state.changed(&event));
    assert!(!state.changed(&event), "the same state again is not sent");
    let mut moved = event.clone();
    moved.status = DeviceStatus::Running;
    assert!(state.changed(&moved));
  }

  #[test]
  fn the_transport_hook_runs_once_for_each_boot() {
    let state = WatcherState::default();
    assert!(state.first_transport("a"));
    assert!(!state.first_transport("a"));
    state.begin_restart("a");
    assert!(state.first_transport("a"), "a restart is a new boot");
    state.forget("a");
    assert!(state.first_transport("a"), "a new start is a new boot");
  }

  #[test]
  fn a_restart_holds_ready_until_the_guest_goes_down() {
    let state = WatcherState::default();
    assert!(!state.restart_pending("a", true), "no restart, no hold");
    state.begin_restart("a");
    assert!(
      state.restart_pending("a", true),
      "the old boot still answers"
    );
    assert!(!state.restart_pending("a", false), "the guest went down");
    assert!(
      !state.restart_pending("a", true),
      "after it went down once, the new boot counts"
    );
  }

  #[test]
  fn the_event_serialises_with_the_field_names_the_frontend_expects() {
    let event = DeviceStatusEvent::new(&device(), DeviceStatus::Booting, Some(booting_probe()));
    let json = serde_json::to_value(&event).expect("serialise");
    assert_eq!(json["id"], "a");
    assert_eq!(json["status"], "booting");
    assert_eq!(json["port"], 5554);
    assert_eq!(json["stalled_at"], "system_boot");
    assert_eq!(json["boot"]["transport_online"], true);
    assert_eq!(json["boot"]["unauthorized"], false);
    assert_eq!(json["boot"]["system_boot_completed"], false);
    assert_eq!(json["boot"]["serial"], "emulator-5554");
    assert!(json["error_message"].is_null());
  }
}
