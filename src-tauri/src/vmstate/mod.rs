//! Pause and resume a running device: the VM stops and keeps its state, the
//! emulator process stays.
//!
//! The emulator console has the verbs (`help avd`, emulator 36.6.11):
//!
//! ```text
//!    avd pause            pause the virtual device
//!    avd resume           resume the virtual device
//!    avd status           query virtual device status
//! ```
//!
//! `avd status` answers `virtual device is running` or `virtual device is
//! stopped`. Measured on this machine (emulator 36.6.11, an API 34 arm64 image
//! with 4 cores): an idle device used 3.5% of one core, and 0.4% while paused.
//! A resume is immediate, and the guest continues where it stopped: its clock
//! does not move while it is paused.
//!
//! While a device is paused the adb server keeps its transport as `device`,
//! but `adb shell` waits until the resume. So [`refusal`] lets
//! [`crate::adb::Adb::run`] refuse a paused device at once, and a stop resumes
//! the device first, so that its recordings and its Quick Boot save work.
//!
//! The record is runtime state only. One run of a device is told apart from
//! the next by its instance, port and boot start, so a record that a device
//! left when it exited never applies to its next run.

use crate::console::{ConsoleError, ConsoleErrorKind, ConsoleTarget, Verb, pool};
use crate::device::{Device, DeviceStatus, DeviceStore};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

/// Sent when a device is paused or resumed.
pub const EVENT: &str = "device-paused";

/// Deadline for `avd status` when the app asks which devices are paused.
const STATUS_TIMEOUT: Duration = Duration::from_secs(3);

/// What `avd status` answers for a paused device.
const STOPPED_REPLY: &str = "virtual device is stopped";

/// The payload of [`EVENT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PausedEvent {
  pub id: String,
  pub paused: bool,
}

/// One run of a device.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Run {
  instance_id: String,
  port: u16,
  boot_started_at: Option<String>,
}

impl Run {
  fn of(device: &Device) -> Self {
    Self {
      instance_id: device.instance_id.clone(),
      port: device.port,
      boot_started_at: device.boot_started_at.clone(),
    }
  }
}

#[derive(Debug, Default)]
struct Registry {
  /// Paused devices, by device id, with the run that was paused.
  paused: HashMap<String, Run>,
  /// Runs already asked whether they are paused. An emulator that the app
  /// adopted at launch can be paused already.
  checked: HashSet<Run>,
}

fn registry() -> MutexGuard<'static, Registry> {
  static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
  REGISTRY
    .get_or_init(Mutex::default)
    .lock()
    .unwrap_or_else(|e| e.into_inner())
}

/// The app, for [`refusal`], which runs where no handle is given.
static APP: OnceLock<AppHandle> = OnceLock::new();

/// True when the record is for this run of the device, and the run is up.
/// Pure.
fn applies(run: &Run, device: &Device) -> bool {
  device.status == DeviceStatus::Running && *run == Run::of(device)
}

/// True when `device` is paused in its current run.
pub fn is_paused(device: &Device) -> bool {
  registry()
    .paused
    .get(&device.id)
    .is_some_and(|run| applies(run, device))
}

/// The paused device on a console port, from a registry and the catalog.
/// Pure.
fn paused_on_port<'a>(
  paused: &HashMap<String, Run>,
  devices: &'a [Device],
  port: u16,
) -> Option<&'a Device> {
  devices.iter().find(|device| {
    device.port == port
      && paused
        .get(&device.id)
        .is_some_and(|run| applies(run, device))
  })
}

/// Why an adb command for `serial` must not run now: its device is paused,
/// and adb would wait for the resume. `None` for any other serial.
pub fn refusal(serial: &str) -> Option<String> {
  let port: u16 = serial.strip_prefix("emulator-")?.parse().ok()?;
  let app = APP.get()?;
  let paused = registry().paused.clone();
  if paused.is_empty() {
    return None;
  }
  let devices = app.try_state::<DeviceStore>()?.list();
  paused_on_port(&paused, &devices, port)
    .map(|device| format!("{} is paused. Resume it first.", device.display_name))
}

/// Forget a device's pause, for a device whose emulator stopped.
pub fn forget(device_id: &str) {
  registry().paused.remove(device_id);
}

fn target(device: &Device) -> ConsoleTarget {
  ConsoleTarget {
    instance_id: device.instance_id.clone(),
    port: device.port,
    adb_path: crate::sdk::detect_sdk().map(|sdk| crate::sdk::get_adb_path(&sdk)),
  }
}

fn announce(app: &AppHandle, id: &str, paused: bool) {
  let event = PausedEvent {
    id: id.to_string(),
    paused,
  };
  if let Err(error) = app.emit(EVENT, &event) {
    log::warn!("could not send {EVENT} for {id}: {error}");
  }
}

fn failed(device: &Device, action: &str, error: &ConsoleError) -> String {
  match error.kind {
    ConsoleErrorKind::Timeout => format!(
      "{} did not answer the {action} in time. Try again.",
      device.display_name
    ),
    _ => format!(
      "Could not {action} {}: {}",
      device.display_name, error.message
    ),
  }
}

/// A device in the catalog that is running, or why not.
fn running(app: &AppHandle, id: &str) -> Result<Device, String> {
  let device = app
    .state::<DeviceStore>()
    .get(id)
    .ok_or("Device not found")?;
  if device.status != DeviceStatus::Running || device.port == 0 {
    return Err(format!(
      "{} is not running. Only a running device can pause.",
      device.display_name
    ));
  }
  Ok(device)
}

/// Pause a running device. Pausing a paused device does nothing.
pub async fn pause(app: &AppHandle, id: &str) -> Result<(), String> {
  let _ = APP.set(app.clone());
  let device = running(app, id)?;
  if is_paused(&device) {
    return Ok(());
  }
  pool()
    .execute(&target(&device), &Verb::AvdPause)
    .await
    .map_err(|error| failed(&device, "pause", &error))?;
  registry()
    .paused
    .insert(device.id.clone(), Run::of(&device));
  announce(app, &device.id, true);
  log::info!("{} paused", device.display_name);
  Ok(())
}

/// Resume a paused device. Resuming a device that runs does nothing.
pub async fn resume(app: &AppHandle, id: &str) -> Result<(), String> {
  let _ = APP.set(app.clone());
  let device = app
    .state::<DeviceStore>()
    .get(id)
    .ok_or("Device not found")?;
  if !is_paused(&device) {
    return Ok(());
  }
  send_resume(&device).await?;
  forget(&device.id);
  announce(app, &device.id, false);
  log::info!("{} resumed", device.display_name);
  Ok(())
}

async fn send_resume(device: &Device) -> Result<(), String> {
  pool()
    .execute(&target(device), &Verb::AvdResume)
    .await
    .map(|_| ())
    .map_err(|error| failed(device, "resume", &error))
}

/// Resume a device that is about to stop, so its recordings finish and its
/// Quick Boot state saves. Takes the record whatever the status, because the
/// stop has marked the device `stopping` already when a batch calls it.
pub async fn resume_before_stop(app: Option<&AppHandle>, device: &Device) {
  let paused = registry()
    .paused
    .get(&device.id)
    .is_some_and(|run| *run == Run::of(device));
  if !paused {
    return;
  }
  if let Err(error) = send_resume(device).await {
    log::warn!("{error}");
  }
  forget(&device.id);
  if let Some(app) = app {
    announce(app, &device.id, false);
  }
}

/// True when an `avd status` reply says the VM is paused. Pure.
pub fn reply_is_paused(reply: &str) -> bool {
  reply
    .lines()
    .any(|line| line.trim().eq_ignore_ascii_case(STOPPED_REPLY))
}

/// The paused devices. A running device that this app has not paused is
/// asked once per run, because an emulator adopted at launch can be paused.
pub async fn paused_ids(app: &AppHandle) -> Vec<String> {
  let _ = APP.set(app.clone());
  let devices = app.state::<DeviceStore>().list();
  let unknown: Vec<Device> = {
    let mut registry = registry();
    let Registry { paused, checked } = &mut *registry;
    devices
      .iter()
      .filter(|device| device.status == DeviceStatus::Running && device.port != 0)
      .filter(|device| checked.insert(Run::of(device)))
      .filter(|device| !paused.contains_key(&device.id))
      .cloned()
      .collect()
  };
  for device in unknown {
    let reply = pool()
      .execute_with(&target(&device), &Verb::AvdStatus, STATUS_TIMEOUT)
      .await;
    if reply.is_ok_and(|reply| reply_is_paused(&reply.text())) {
      registry()
        .paused
        .insert(device.id.clone(), Run::of(&device));
    }
  }
  devices
    .iter()
    .filter(|device| is_paused(device))
    .map(|device| device.id.clone())
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  fn device(id: &str, port: u16, status: DeviceStatus) -> Device {
    Device {
      id: id.to_string(),
      display_name: format!("Device {id}"),
      instance_id: format!("instance-{id}"),
      port,
      status,
      boot_started_at: Some("2026-12-19T10:00:00Z".to_string()),
      ..Device::default()
    }
  }

  #[test]
  fn a_pause_applies_to_its_own_run_only() {
    let running = device("a", 5554, DeviceStatus::Running);
    let run = Run::of(&running);
    assert!(applies(&run, &running));

    let restarted = Device {
      boot_started_at: Some("2026-12-19T11:00:00Z".to_string()),
      ..running.clone()
    };
    assert!(!applies(&run, &restarted), "a new boot is a new run");

    let moved = Device {
      port: 5556,
      ..running.clone()
    };
    assert!(!applies(&run, &moved));

    for status in [
      DeviceStatus::Stopped,
      DeviceStatus::Booting,
      DeviceStatus::Stopping,
      DeviceStatus::Error,
    ] {
      let other = Device {
        status,
        ..running.clone()
      };
      assert!(!applies(&run, &other), "{status:?}");
    }
  }

  #[test]
  fn only_the_paused_device_on_a_port_is_refused() {
    let a = device("a", 5554, DeviceStatus::Running);
    let b = device("b", 5556, DeviceStatus::Running);
    let paused = HashMap::from([("a".to_string(), Run::of(&a))]);
    let devices = vec![a.clone(), b];
    assert_eq!(
      paused_on_port(&paused, &devices, 5554).map(|d| d.id.as_str()),
      Some("a")
    );
    assert!(paused_on_port(&paused, &devices, 5556).is_none());

    // Device a stopped, and device c took its port.
    let c = device("c", 5554, DeviceStatus::Running);
    let devices = vec![
      Device {
        port: 0,
        status: DeviceStatus::Stopped,
        ..a
      },
      c,
    ];
    assert!(
      paused_on_port(&paused, &devices, 5554).is_none(),
      "a pause never moves to the next device on its port"
    );
  }

  #[test]
  fn the_status_reply_says_when_the_vm_is_paused() {
    assert!(reply_is_paused("virtual device is stopped"));
    assert!(reply_is_paused("virtual device is stopped\nOK"));
    assert!(!reply_is_paused("virtual device is running"));
    assert!(!reply_is_paused(""));
  }
}
