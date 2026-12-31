//! Launch-time reconciliation, exit-time cleanup, and the rules that decide
//! what a probe result means for a device's status.
//!
//! Before this existed there was no `.setup()` hook, no `RunEvent` handler and
//! no `Drop`: quitting EmuFleet orphaned every QEMU process it had started.
//! On Unix they were reparented to init, on Windows nothing held them in a Job
//! Object, and either way each orphan kept its `multiinstance.lock` and its
//! console port. The next launch then trusted a record that said `running`
//! without ever checking, so the fleet drifted further from reality every time.

use crate::device::{self, Device, DeviceStatus, DeviceStore};
use crate::emulator::{self, EmulatorBootStatus, EmulatorStore, LiveConsole};
use crate::lifecycle::resume::ANSWER_DEADLINE;
use crate::runtime::teardown;
use chrono::{DateTime, Utc};
use std::path::Path;
use std::time::Duration;

/// How long a device may stay in `Booting` before it is shown as not
/// responding.
///
/// Three minutes: a cold first boot of a Play-Store system image on a slow
/// host routinely passes ninety seconds. The deadline never kills anything: an
/// emulator that is still alive keeps running as `NotResponding`, and moves to
/// `Running` when its checks pass.
pub const BOOT_DEADLINE: Duration = Duration::from_secs(180);

/// Shown when a boot passes the deadline and nothing of the emulator answers.
pub const BOOT_DEADLINE_MESSAGE: &str =
  "The emulator did not finish booting within 3 minutes and no longer answers.";

/// Shown when a `Booting` record has no boot clock at all, which only happens
/// for records written before the clock existed.
pub const BOOT_CLOCK_UNKNOWN_MESSAGE: &str =
  "The emulator was left mid-boot by a previous session and is no longer running.";

/// How many consecutive ticks a `Running` device may go without its adb
/// transport before the watcher treats it as a guest restart (when the
/// emulator is still there) or as gone (when it is not).
///
/// One is not enough: a single missed answer is an adbd restart (`adb root`)
/// or a host that just woke up, and a demotion on it used to clear the port
/// of a live emulator.
pub const MISSES_BEFORE_RESTART: u32 = 2;

/// How many consecutive ticks with nothing of the emulator answering it takes
/// to settle a device as stopped. Only a device with no process handle (one
/// adopted at launch) can get here: a held process reports its own exit.
pub const MISSES_BEFORE_STOPPED: u32 = 3;

/// What a tick concluded about one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transition {
  /// Nothing to change.
  Hold,
  ToRunning,
  /// A running device's guest restarts: back to `Booting` with a new clock.
  ToBooting,
  ToNotResponding(String),
  /// The guest does not wake up from its saved state: start the device again
  /// without it ([`crate::lifecycle::resume::start_cold`]). Writes nothing.
  ToColdStart,
  ToStopped,
  ToError(String),
}

/// What one tick saw of one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
  pub status: DeviceStatus,
  /// The guest's boot barriers. For a running device only the transport is
  /// asked; the other barriers are not asked again.
  pub boot: EmulatorBootStatus,
  /// The emulator process is alive, or its console or adb transport answers.
  pub reachable: bool,
  /// Consecutive ticks without the transport (running) or without anything
  /// that answers (not responding), this one included.
  pub misses: u32,
  /// How long the current boot has gone on. `None` with no boot clock.
  pub age: Option<Duration>,
  /// How long the guest has been up since its saved state was loaded. `None`
  /// for a cold boot.
  pub resumed_for: Option<Duration>,
}

/// How long the current boot attempt has been going, or `None` when the record
/// carries no start time. A start time in the future (clock change, restored
/// backup) counts as zero rather than as an error.
pub fn boot_age(started_at: Option<&str>, now: DateTime<Utc>) -> Option<Duration> {
  let started = DateTime::parse_from_rfc3339(started_at?).ok()?;
  Some(
    now
      .signed_duration_since(started.with_timezone(&Utc))
      .to_std()
      .unwrap_or(Duration::ZERO),
  )
}

/// The reason shown for a device that passed the boot deadline while its
/// emulator is still alive. Pure.
pub fn not_responding_message(boot: &EmulatorBootStatus) -> String {
  let waiting = match boot.stalled_at() {
    Some("unauthorized") => {
      return "The device did not accept EmuFleet's adb key within 3 minutes. The emulator is \
              still running. Stop the device. If this continues, wipe its data."
        .to_string();
    }
    Some("transport") => "adb to connect",
    Some("system_boot") => "Android to finish its boot",
    Some("boot_animation") => "the boot animation to stop",
    Some("package_manager") => "the package manager",
    _ => "its checks",
  };
  format!(
    "The device did not finish booting within 3 minutes. It waits for {waiting}. The emulator \
     is still running: wait, or stop the device."
  )
}

/// The whole status machine, as one pure function.
///
/// It asks for a new start only when a guest did not wake up from its saved
/// state. Any other emulator that is alive or answers is never killed, nor
/// demoted to `Stopped` or `Error`: at the boot deadline it becomes
/// `NotResponding` and keeps running, and it moves to `Running` when its
/// checks pass. An emulator that exits is settled by the watcher from its exit
/// code, not here.
pub fn decide(observation: &Observation, deadline: Duration) -> Transition {
  let ready = observation.boot.is_ready();
  match observation.status {
    DeviceStatus::Running => {
      if observation.boot.transport_online {
        Transition::Hold
      } else if !observation.reachable {
        if observation.misses >= MISSES_BEFORE_STOPPED {
          Transition::ToStopped
        } else {
          Transition::Hold
        }
      } else if observation.misses >= MISSES_BEFORE_RESTART {
        // The emulator is there and adb lost the guest: a reboot, or an
        // adbd restart. Probe the boot barriers again.
        Transition::ToBooting
      } else {
        Transition::Hold
      }
    }
    DeviceStatus::Booting => {
      if ready {
        return Transition::ToRunning;
      }
      if observation.reachable
        && observation
          .resumed_for
          .is_some_and(|up| up >= ANSWER_DEADLINE)
      {
        return Transition::ToColdStart;
      }
      match observation.age {
        Some(age) if age < deadline => Transition::Hold,
        _ if observation.reachable => {
          Transition::ToNotResponding(not_responding_message(&observation.boot))
        }
        Some(_) => Transition::ToError(BOOT_DEADLINE_MESSAGE.to_string()),
        None => Transition::ToError(BOOT_CLOCK_UNKNOWN_MESSAGE.to_string()),
      }
    }
    DeviceStatus::NotResponding => {
      if ready {
        Transition::ToRunning
      } else if !observation.reachable && observation.misses >= MISSES_BEFORE_STOPPED {
        Transition::ToStopped
      } else {
        Transition::Hold
      }
    }
    // A stop in progress belongs to the stop path.
    DeviceStatus::Stopping | DeviceStatus::Stopped | DeviceStatus::Error => Transition::Hold,
  }
}

/// The record as a tick saw it. Every write a tick makes is conditional on the
/// stored record still looking like this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot<'a> {
  pub id: &'a str,
  pub status: DeviceStatus,
  pub port: u16,
  pub instance_id: &'a str,
}

impl<'a> Snapshot<'a> {
  pub fn of(device: &'a Device) -> Self {
    Self {
      id: &device.id,
      status: device.status,
      port: device.port,
      instance_id: &device.instance_id,
    }
  }

  /// True while the stored record is still the one the decision was made from.
  pub fn still_current(&self, stored: &Device) -> bool {
    stored.status == self.status
      && stored.port == self.port
      && stored.instance_id == self.instance_id
  }
}

/// What a settled transition actually did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Applied {
  pub status: DeviceStatus,
  /// The console port this write freed, if any. Only ever `Some` when the
  /// compare-and-set succeeded, so a port that has since been handed to another
  /// device can never be released out from under it.
  pub released_port: Option<u16>,
}

/// Apply a transition to the store, but only while the record still matches the
/// snapshot the decision was made from. `None` when nothing was written.
///
/// The `Ok(false)` case used to be reported as a successful transition, so a
/// device deleted mid-tick still produced a status event, a port release and a
/// UI row for a record that no longer existed.
pub fn apply(
  devices: &DeviceStore,
  snapshot: Snapshot<'_>,
  transition: &Transition,
) -> Option<Applied> {
  let guard = |stored: &Device| snapshot.still_current(stored);
  let (status, result) = match transition {
    Transition::Hold | Transition::ToColdStart => return None,
    Transition::ToRunning => (
      DeviceStatus::Running,
      devices.mutate_if(snapshot.id, guard, device::set_running),
    ),
    Transition::ToBooting => {
      let started = Utc::now().to_rfc3339();
      (
        DeviceStatus::Booting,
        devices.mutate_if(snapshot.id, guard, |stored| {
          device::set_booting_again(stored, started)
        }),
      )
    }
    Transition::ToNotResponding(message) => {
      let message = message.clone();
      (
        DeviceStatus::NotResponding,
        devices.mutate_if(snapshot.id, guard, |stored| {
          device::set_not_responding(stored, message)
        }),
      )
    }
    Transition::ToStopped => (
      DeviceStatus::Stopped,
      devices.mutate_if(snapshot.id, guard, device::set_stopped),
    ),
    Transition::ToError(message) => {
      let message = message.clone();
      (
        DeviceStatus::Error,
        devices.mutate_if(snapshot.id, guard, |stored| {
          device::set_error(stored, message)
        }),
      )
    }
  };
  match result {
    Ok(true) => {
      // Every path that takes a device out of `Booting`/`Running` comes through
      // here — a crash the probe noticed, a boot that blew its deadline, an
      // emulator somebody killed from outside. A device that stopped without
      // anyone pressing Stop still owns a followed `adb logcat`, a recording
      // and a tile stream, and none of them notice on their own; a frame stream
      // would fail five captures before giving up, and a repeating recording
      // would start a fresh segment against a serial that no longer exists.
      //
      // `teardown::for_device` is idempotent, so a stop racing this detection —
      // which is constant — costs nothing.
      if !status.is_active() {
        let stopped = teardown::for_device(snapshot.id, snapshot.instance_id, snapshot.port);
        if !stopped.is_empty() {
          log::info!("{} went away, stopped: {stopped}", snapshot.id);
        }
      }
      Some(Applied {
        status,
        released_port: (!status.is_active() && snapshot.port != 0).then_some(snapshot.port),
      })
    }
    Ok(false) => {
      log::debug!(
        "dropped a stale {transition:?} for {}: the record moved on during the probe",
        snapshot.id
      );
      None
    }
    Err(e) => {
      log::error!("could not persist a status change for {}: {e}", snapshot.id);
      None
    }
  }
}

/// What reconciliation decided for one record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReconcileAction {
  /// A live console is running this device's AVD; take it over on that port.
  Adopt { id: String, console_port: u16 },
  /// The record claims to be running and nothing is. Release it.
  Release { id: String },
  /// The record is already stopped but still names a port. Clear it, so the
  /// number can never be used to aim a kill at whatever took it since.
  ClearStalePort { id: String },
}

impl ReconcileAction {
  pub fn id(&self) -> &str {
    match self {
      Self::Adopt { id, .. } | Self::Release { id } | Self::ClearStalePort { id } => id,
    }
  }
}

/// Match persisted records against the emulators actually listening.
///
/// Pure, so the whole adoption policy is testable without an SDK. The output is
/// ordered by device id, so a report is stable between runs.
pub fn plan_reconcile(records: &[Device], live: &[LiveConsole]) -> Vec<ReconcileAction> {
  let mut sorted: Vec<&Device> = records.iter().collect();
  sorted.sort_by(|a, b| a.id.cmp(&b.id));

  let mut claimed: Vec<u16> = Vec::new();
  let mut actions = Vec::new();
  for device in sorted {
    let matched = live.iter().find(|console| {
      !claimed.contains(&console.console_port)
        && emulator::avd_names_match(&device.avd_name, &console.avd_name)
    });
    if let Some(console) = matched {
      claimed.push(console.console_port);
      actions.push(ReconcileAction::Adopt {
        id: device.id.clone(),
        console_port: console.console_port,
      });
    } else if device.status.is_active() {
      actions.push(ReconcileAction::Release {
        id: device.id.clone(),
      });
    } else if device.port != 0 {
      actions.push(ReconcileAction::ClearStalePort {
        id: device.id.clone(),
      });
    }
  }
  actions
}

/// Summary of a reconciliation pass, for the log and for tests.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ReconcileReport {
  pub adopted: Vec<String>,
  pub released: Vec<String>,
  pub ports_cleared: Vec<String>,
}

impl ReconcileReport {
  pub fn is_empty(&self) -> bool {
    self.adopted.is_empty() && self.released.is_empty() && self.ports_cleared.is_empty()
  }
}

/// Bring the persisted fleet back in line with the machine.
///
/// Call this once, from the Tauri `.setup()` hook, before the UI can ask for a
/// device list. Without an SDK there is nothing to scan, so every active record
/// is simply released: a record that says `running` with no emulator binary
/// present is certainly wrong.
pub async fn reconcile(
  sdk_path: Option<&Path>,
  devices: &DeviceStore,
  emulator: &EmulatorStore,
) -> ReconcileReport {
  let records = devices.list();
  // Taken before the scan, which is seconds of TCP probes and `adb` identity
  // questions with the UI already up and able to start a device.
  let held_before_scan = emulator.ports.taken_ports();
  let live = match sdk_path {
    Some(sdk) => emulator::scan_live_consoles(sdk).await,
    None => Vec::new(),
  };

  let mut report = ReconcileReport::default();
  for action in plan_reconcile(&records, &live) {
    log::info!("reconcile: {action:?} for device {}", action.id());
    match action {
      ReconcileAction::Adopt { id, console_port } => {
        emulator.ports.reserve(console_port);
        // A guest that has finished its boot is adopted as running. Adopted
        // as booting it got a new boot clock, and with no process handle a
        // missed check then left it with nothing to stop it by.
        let ready = match sdk_path {
          Some(sdk) => EmulatorStore::boot_status_async(sdk, console_port)
            .await
            .is_ready(),
          None => false,
        };
        let status = if ready {
          DeviceStatus::Running
        } else {
          DeviceStatus::Booting
        };
        let started = Utc::now().to_rfc3339();
        if let Err(e) = devices.mark_adopted(&id, console_port, status, started) {
          log::error!("could not adopt {id}: {e}");
          continue;
        }
        report.adopted.push(id);
      }
      ReconcileAction::Release { id } => {
        if let Err(e) = devices.mark_stopped(&id) {
          log::error!("could not release {id}: {e}");
          continue;
        }
        report.released.push(id);
      }
      ReconcileAction::ClearStalePort { id } => {
        if let Err(e) = devices.mark_stopped(&id) {
          log::error!("could not clear the stale port on {id}: {e}");
          continue;
        }
        report.ports_cleared.push(id);
      }
    }
  }

  // Anything the pool still holds that we did not just adopt was never real —
  // except a reservation made while the scan was running, which belongs to a
  // launch this reconciliation knows nothing about.
  let live_ports: Vec<u16> = live.iter().map(|c| c.console_port).collect();
  emulator.ports.retain(&ports_to_keep(
    &live_ports,
    &held_before_scan,
    &emulator.ports.taken_ports(),
  ));
  report
}

/// Which console ports the pool should still hold after a reconciliation scan.
///
/// The live consoles, plus anything reserved *since* the scan began. Retaining
/// against the live list alone evicted the reservation of a device the user
/// started during the scan: the pool then handed the same port to the next
/// launch (a cold emulator has not bound its console socket yet, so the TCP
/// probe says free) and two emulators were launched on one pair.
pub fn ports_to_keep(live: &[u16], held_before_scan: &[u16], held_now: &[u16]) -> Vec<u16> {
  let mut keep = live.to_vec();
  for port in held_now {
    if !held_before_scan.contains(port) && !keep.contains(port) {
      keep.push(*port);
    }
  }
  keep
}

/// Stop everything this session started, and record it, before the process
/// goes away. Synchronous on purpose: it runs from the `RunEvent` handler on
/// the event-loop thread, where there is no runtime left to await on.
pub fn shutdown_all(
  sdk_path: Option<&Path>,
  devices: &DeviceStore,
  emulator: &EmulatorStore,
) -> usize {
  let stopped = emulator.shutdown(sdk_path);
  for device in devices.list() {
    if device.status.is_active()
      && let Err(e) = devices.mark_stopped(&device.id)
    {
      log::error!("could not record the shutdown of {}: {e}", device.id);
    }
  }
  stopped
}

#[cfg(test)]
mod tests {
  use super::{
    ANSWER_DEADLINE, Applied, BOOT_CLOCK_UNKNOWN_MESSAGE, BOOT_DEADLINE, BOOT_DEADLINE_MESSAGE,
    MISSES_BEFORE_RESTART, MISSES_BEFORE_STOPPED, Observation, ReconcileAction, Snapshot,
    Transition, apply, boot_age, decide, plan_reconcile, ports_to_keep,
  };
  use crate::device::{Device, DeviceStatus};
  use crate::emulator::{EmulatorBootStatus, LiveConsole};
  use chrono::{TimeZone, Utc};
  use std::time::Duration;

  fn device(id: &str, status: DeviceStatus, port: u16) -> Device {
    Device {
      id: id.to_string(),
      display_name: format!("Device {id}"),
      avd_name: format!("emufleet_{id}"),
      preset_id: "google-pixel-8-2023".to_string(),
      api_level: 34,
      abi: "arm64-v8a".to_string(),
      tag: "google_apis".to_string(),
      status,
      port,
      created_at: "2026-05-18T00:00:00Z".to_string(),
      instance_id: format!("instance-{id}"),
      error_message: None,
      boot_started_at: None,
      boot_policy: crate::snapshot::BootPolicy::ColdBoot,
      ..Device::default()
    }
  }

  fn observe(status: DeviceStatus, boot: EmulatorBootStatus, reachable: bool) -> Observation {
    Observation {
      status,
      boot,
      reachable,
      misses: 0,
      age: Some(Duration::from_secs(5)),
      resumed_for: None,
    }
  }

  fn ready() -> EmulatorBootStatus {
    EmulatorBootStatus {
      serial: "emulator-5554".to_string(),
      unauthorized: false,
      transport_online: true,
      system_boot_completed: true,
      boot_animation_stopped: true,
      package_manager_ready: true,
    }
  }

  fn half_booted() -> EmulatorBootStatus {
    EmulatorBootStatus {
      system_boot_completed: false,
      ..ready()
    }
  }

  fn offline() -> EmulatorBootStatus {
    EmulatorBootStatus::offline("emulator-5554".to_string())
  }

  #[test]
  fn a_ready_device_is_promoted_from_booting_and_not_responding() {
    for status in [DeviceStatus::Booting, DeviceStatus::NotResponding] {
      assert_eq!(
        decide(&observe(status, ready(), true), BOOT_DEADLINE),
        Transition::ToRunning,
        "{status:?}"
      );
    }
    assert_eq!(
      decide(
        &observe(DeviceStatus::Running, ready(), true),
        BOOT_DEADLINE
      ),
      Transition::Hold
    );
  }

  /// R1: the boot deadline used to kill the emulator. A device that is alive
  /// is kept, shown as not responding, with the reason.
  #[test]
  fn a_live_boot_past_the_deadline_is_not_responding_and_never_killed() {
    let mut late = observe(DeviceStatus::Booting, half_booted(), true);
    late.age = Some(BOOT_DEADLINE);
    match decide(&late, BOOT_DEADLINE) {
      Transition::ToNotResponding(message) => {
        assert!(message.contains("still running"), "{message}");
        assert!(message.contains("Android to finish its boot"), "{message}");
      }
      other => panic!("expected not responding, got {other:?}"),
    }
    late.boot = EmulatorBootStatus::unauthorized("emulator-5554".to_string());
    match decide(&late, BOOT_DEADLINE) {
      Transition::ToNotResponding(message) => assert!(message.contains("adb key"), "{message}"),
      other => panic!("expected not responding, got {other:?}"),
    }
  }

  /// The emulator shows the last picture and nothing in the guest answers. A
  /// wait of three minutes, and the same again at each later start, is what a
  /// user would see.
  #[test]
  fn a_guest_that_does_not_wake_up_starts_cold() {
    let resumed = |up, boot, reachable| {
      let mut seen = observe(DeviceStatus::Booting, boot, reachable);
      seen.resumed_for = Some(up);
      decide(&seen, BOOT_DEADLINE)
    };
    let short = ANSWER_DEADLINE - Duration::from_secs(1);
    assert_eq!(resumed(short, offline(), true), Transition::Hold);
    assert_eq!(
      resumed(ANSWER_DEADLINE, offline(), true),
      Transition::ToColdStart
    );
    assert_eq!(
      resumed(ANSWER_DEADLINE, half_booted(), true),
      Transition::ToColdStart
    );
    assert_eq!(
      resumed(ANSWER_DEADLINE, ready(), true),
      Transition::ToRunning
    );
    // An emulator that is gone is settled by its exit.
    assert_eq!(resumed(ANSWER_DEADLINE, offline(), false), Transition::Hold);
    // A cold boot takes as long as it takes.
    let mut cold = observe(DeviceStatus::Booting, offline(), true);
    cold.age = Some(ANSWER_DEADLINE * 4);
    assert_eq!(decide(&cold, BOOT_DEADLINE), Transition::Hold);
  }

  #[test]
  fn a_boot_inside_the_deadline_is_left_alone() {
    let mut early = observe(DeviceStatus::Booting, offline(), true);
    early.age = Some(BOOT_DEADLINE - Duration::from_secs(1));
    assert_eq!(decide(&early, BOOT_DEADLINE), Transition::Hold);
  }

  #[test]
  fn a_boot_past_the_deadline_that_nothing_answers_is_an_error() {
    let mut gone = observe(DeviceStatus::Booting, offline(), false);
    gone.age = Some(BOOT_DEADLINE + Duration::from_secs(1));
    assert_eq!(
      decide(&gone, BOOT_DEADLINE),
      Transition::ToError(BOOT_DEADLINE_MESSAGE.to_string())
    );
    gone.age = None;
    assert_eq!(
      decide(&gone, BOOT_DEADLINE),
      Transition::ToError(BOOT_CLOCK_UNKNOWN_MESSAGE.to_string())
    );
  }

  /// L4: a running device whose emulator is alive is never demoted to
  /// stopped. Losing adb is a guest restart.
  #[test]
  fn a_running_device_that_loses_adb_restarts_its_boot_checks() {
    let mut lost = observe(DeviceStatus::Running, offline(), true);
    for misses in 0..MISSES_BEFORE_RESTART {
      lost.misses = misses;
      assert_eq!(decide(&lost, BOOT_DEADLINE), Transition::Hold, "{misses}");
    }
    lost.misses = MISSES_BEFORE_RESTART;
    assert_eq!(decide(&lost, BOOT_DEADLINE), Transition::ToBooting);
    lost.misses = 50;
    assert_eq!(
      decide(&lost, BOOT_DEADLINE),
      Transition::ToBooting,
      "never stopped while alive"
    );
  }

  #[test]
  fn a_running_device_that_nothing_answers_is_stopped_after_a_run_of_misses() {
    let mut gone = observe(DeviceStatus::Running, offline(), false);
    gone.misses = MISSES_BEFORE_STOPPED - 1;
    assert_eq!(decide(&gone, BOOT_DEADLINE), Transition::Hold);
    gone.misses = MISSES_BEFORE_STOPPED;
    assert_eq!(decide(&gone, BOOT_DEADLINE), Transition::ToStopped);
  }

  #[test]
  fn a_not_responding_device_stays_while_it_is_alive() {
    let mut stuck = observe(DeviceStatus::NotResponding, half_booted(), true);
    stuck.misses = 99;
    assert_eq!(decide(&stuck, BOOT_DEADLINE), Transition::Hold);
    stuck.reachable = false;
    assert_eq!(decide(&stuck, BOOT_DEADLINE), Transition::ToStopped);
  }

  #[test]
  fn settled_and_stopping_devices_are_left_to_their_own_paths() {
    for status in [
      DeviceStatus::Stopping,
      DeviceStatus::Stopped,
      DeviceStatus::Error,
    ] {
      let mut quiet = observe(status, offline(), false);
      quiet.misses = 99;
      quiet.age = None;
      assert_eq!(
        decide(&quiet, BOOT_DEADLINE),
        Transition::Hold,
        "{status:?}"
      );
      assert_eq!(
        decide(&observe(status, ready(), true), BOOT_DEADLINE),
        Transition::Hold,
        "{status:?}"
      );
    }
  }

  #[test]
  fn boot_age_reads_an_rfc3339_stamp() {
    let now = Utc.with_ymd_and_hms(2026, 8, 29, 12, 5, 0).unwrap();
    assert_eq!(
      boot_age(Some("2026-08-29T12:00:00Z"), now),
      Some(Duration::from_secs(300))
    );
    assert_eq!(
      boot_age(Some("2026-08-29T14:00:00+02:00"), now),
      Some(Duration::from_secs(300)),
      "offsets are honoured"
    );
  }

  #[test]
  fn a_clock_that_went_backwards_reads_as_zero_not_as_unknown() {
    let now = Utc.with_ymd_and_hms(2026, 8, 29, 12, 0, 0).unwrap();
    assert_eq!(
      boot_age(Some("2026-08-29T13:00:00Z"), now),
      Some(Duration::ZERO)
    );
  }

  #[test]
  fn a_missing_or_unparsable_stamp_has_no_age() {
    let now = Utc.with_ymd_and_hms(2026, 8, 29, 12, 0, 0).unwrap();
    assert_eq!(boot_age(None, now), None);
    assert_eq!(boot_age(Some("yesterday"), now), None);
  }

  #[test]
  fn a_running_record_with_no_live_console_is_released() {
    let records = vec![device("a", DeviceStatus::Running, 5554)];
    assert_eq!(
      plan_reconcile(&records, &[]),
      vec![ReconcileAction::Release {
        id: "a".to_string()
      }]
    );
  }

  #[test]
  fn a_stopped_record_that_still_names_a_port_is_cleared() {
    // Exactly the shape found in a live install: two stopped devices holding
    // 5574 and 5576, which the old allocator then refused to reuse.
    let records = vec![
      device("a", DeviceStatus::Stopped, 5574),
      device("b", DeviceStatus::Stopped, 5576),
    ];
    assert_eq!(
      plan_reconcile(&records, &[]),
      vec![
        ReconcileAction::ClearStalePort {
          id: "a".to_string()
        },
        ReconcileAction::ClearStalePort {
          id: "b".to_string()
        },
      ]
    );
  }

  #[test]
  fn a_clean_stopped_record_needs_no_action() {
    let records = vec![device("a", DeviceStatus::Stopped, 0)];
    assert!(plan_reconcile(&records, &[]).is_empty());
  }

  #[test]
  fn a_matching_live_console_is_adopted_on_whatever_port_it_is_really_on() {
    let records = vec![device("a", DeviceStatus::Running, 5554)];
    let live = vec![LiveConsole {
      console_port: 5560,
      avd_name: "emufleet_a".to_string(),
    }];
    assert_eq!(
      plan_reconcile(&records, &live),
      vec![ReconcileAction::Adopt {
        id: "a".to_string(),
        console_port: 5560
      }]
    );
  }

  #[test]
  fn a_stopped_record_whose_emulator_is_actually_up_is_adopted_too() {
    let records = vec![device("a", DeviceStatus::Stopped, 0)];
    let live = vec![LiveConsole {
      console_port: 5554,
      avd_name: "emufleet_a".to_string(),
    }];
    assert_eq!(
      plan_reconcile(&records, &live),
      vec![ReconcileAction::Adopt {
        id: "a".to_string(),
        console_port: 5554
      }]
    );
  }

  #[test]
  fn a_console_running_somebody_elses_avd_is_never_adopted() {
    let records = vec![device("a", DeviceStatus::Running, 5554)];
    let live = vec![LiveConsole {
      console_port: 5554,
      avd_name: "Pixel_8_API_34".to_string(),
    }];
    assert_eq!(
      plan_reconcile(&records, &live),
      vec![ReconcileAction::Release {
        id: "a".to_string()
      }]
    );
  }

  #[test]
  fn one_console_is_adopted_by_one_device_only() {
    let mut second = device("b", DeviceStatus::Running, 0);
    second.avd_name = "emufleet_a".to_string();
    let records = vec![device("a", DeviceStatus::Running, 5554), second];
    let live = vec![LiveConsole {
      console_port: 5554,
      avd_name: "emufleet_a".to_string(),
    }];
    assert_eq!(
      plan_reconcile(&records, &live),
      vec![
        ReconcileAction::Adopt {
          id: "a".to_string(),
          console_port: 5554
        },
        ReconcileAction::Release {
          id: "b".to_string()
        },
      ]
    );
  }

  #[test]
  fn the_plan_is_ordered_by_device_id() {
    let records = vec![
      device("c", DeviceStatus::Running, 0),
      device("a", DeviceStatus::Running, 0),
      device("b", DeviceStatus::Running, 0),
    ];
    let plan = plan_reconcile(&records, &[]);
    let ids: Vec<&str> = plan.iter().map(|action| action.id()).collect();
    assert_eq!(ids, vec!["a", "b", "c"]);
  }

  #[tokio::test]
  async fn reconciling_without_an_sdk_releases_every_active_record() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let devices = crate::device::DeviceStore::new(dir.path().to_path_buf());
    devices
      .insert(device("a", DeviceStatus::Running, 5554))
      .expect("insert");
    devices
      .insert(device("b", DeviceStatus::Stopped, 5576))
      .expect("insert");
    let emulator = crate::emulator::EmulatorStore::new();
    emulator.ports.reserve(5554);

    let report = super::reconcile(None, &devices, &emulator).await;

    assert_eq!(report.released, vec!["a".to_string()]);
    assert_eq!(report.ports_cleared, vec!["b".to_string()]);
    assert!(report.adopted.is_empty());
    assert_eq!(devices.get("a").expect("a").status, DeviceStatus::Stopped);
    assert_eq!(devices.get("a").expect("a").port, 0);
    assert_eq!(devices.get("b").expect("b").port, 0);
    assert!(
      emulator.ports.taken_ports().is_empty(),
      "a port held for a device that is not running must go back to the pool"
    );
  }

  /// A tick decides from a snapshot taken before an up-to-eight-second probe.
  /// By the time it writes, the user may have stopped the device and started
  /// another one on the same console port.
  #[test]
  fn a_transition_computed_from_a_stale_snapshot_is_dropped() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let devices = crate::device::DeviceStore::new(dir.path().to_path_buf());
    let mut booting = device("a", DeviceStatus::Booting, 5554);
    booting.boot_started_at = Some("2026-08-29T00:00:00Z".to_string());
    devices.insert(booting.clone()).expect("insert");
    let snapshot = Snapshot::of(&booting);

    // Meanwhile: the user stopped it, so the record no longer owns 5554.
    devices.mark_stopped("a").expect("stop");

    let applied = apply(
      &devices,
      snapshot,
      &Transition::ToError(BOOT_DEADLINE_MESSAGE.to_string()),
    );

    assert_eq!(applied, None, "a stale conclusion must not be written");
    let stored = devices.get("a").expect("device");
    assert_eq!(stored.status, DeviceStatus::Stopped);
    assert_eq!(stored.error_message, None);
  }

  #[test]
  fn a_transition_that_lands_reports_the_port_it_freed() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let devices = crate::device::DeviceStore::new(dir.path().to_path_buf());
    let running = device("a", DeviceStatus::Running, 5554);
    devices.insert(running.clone()).expect("insert");

    let applied = apply(&devices, Snapshot::of(&running), &Transition::ToStopped)
      .expect("the record still matched");

    assert_eq!(
      applied,
      Applied {
        status: DeviceStatus::Stopped,
        released_port: Some(5554),
      }
    );
    assert_eq!(devices.get("a").expect("device").port, 0);
  }

  #[test]
  fn a_promotion_frees_no_port_and_a_vanished_device_writes_nothing() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let devices = crate::device::DeviceStore::new(dir.path().to_path_buf());
    let booting = device("a", DeviceStatus::Booting, 5554);
    devices.insert(booting.clone()).expect("insert");

    let applied =
      apply(&devices, Snapshot::of(&booting), &Transition::ToRunning).expect("record matched");
    assert_eq!(
      applied.released_port, None,
      "a running device keeps its port"
    );
    assert_eq!(applied.status, DeviceStatus::Running);

    let ghost = device("ghost", DeviceStatus::Running, 5556);
    assert_eq!(
      apply(&devices, Snapshot::of(&ghost), &Transition::ToStopped),
      None,
      "a record deleted mid-tick must not report a transition"
    );
  }

  /// Reconciliation scans for seconds while the UI is already able to start a
  /// device. A reservation made in that window is not stale state.
  #[test]
  fn a_port_reserved_during_the_scan_survives_the_reclaim() {
    // 5554 was held before the scan and no console answered on it: stale.
    // 5556 was taken by a launch while the scan ran: keep it.
    assert_eq!(ports_to_keep(&[], &[5554], &[5554, 5556]), vec![5556]);
    // A live console is kept whether or not it predates the scan.
    assert_eq!(
      ports_to_keep(&[5560], &[5560, 5554], &[5560, 5554]),
      vec![5560]
    );
    // No duplicates when an adopted port is also newly held.
    assert_eq!(ports_to_keep(&[5560], &[], &[5560]), vec![5560]);
  }

  #[test]
  fn shutdown_marks_every_active_record_stopped() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let devices = crate::device::DeviceStore::new(dir.path().to_path_buf());
    devices
      .insert(device("a", DeviceStatus::Running, 5554))
      .expect("insert");
    devices
      .insert(device("b", DeviceStatus::Booting, 5556))
      .expect("insert");
    devices
      .insert(device("c", DeviceStatus::Stopped, 0))
      .expect("insert");
    let emulator = crate::emulator::EmulatorStore::new();

    super::shutdown_all(None, &devices, &emulator);

    for id in ["a", "b", "c"] {
      let device = devices.get(id).expect("device");
      assert_eq!(device.status, DeviceStatus::Stopped, "{id}");
      assert_eq!(device.port, 0, "{id}");
    }
  }
}
