//! The one way an emulator stops.
//!
//! The order is load-bearing:
//!
//! 1. The record goes to `Stopping`, so the UI shows it and the watcher
//!    leaves the device to this path.
//! 2. The device's read-only fan-out instances stop first: they read the
//!    disks the device's own emulator owns.
//! 3. Live recordings finish while the emulator runs, so their files are
//!    pulled out of the guest.
//! 4. Everything else the device owns stops, before its console port goes
//!    back to the pool.
//! 5. The emulator is told to quit and gets [`crate::emulator::STOP_GRACE`]
//!    to save, then it is killed.
//! 6. The state that a guest without an answer left is removed.
//! 7. The record is stopped and the instance list is cleared.

use super::{Fleet, resume};
use crate::device::Device;
use crate::emulator::StopOutcome;
use crate::fleet::instances::{self, InstanceRecord};
use crate::runtime::teardown;
use std::path::Path;
use tauri::{AppHandle, Manager};

/// Stop a device: its own emulator and every fan-out instance of it.
pub async fn stop(fleet: &Fleet<'_>, device: &Device) -> Result<StopOutcome, String> {
  resume::cancel(&device.id);
  halt(fleet, device).await
}

/// [`stop`], for a caller that starts the device again.
pub(super) async fn halt(fleet: &Fleet<'_>, device: &Device) -> Result<StopOutcome, String> {
  let sdk_path = crate::sdk::detect_sdk().ok_or("No Android SDK detected.")?;
  // A paused device resumes first, so it can save and its recordings finish.
  crate::vmstate::resume_before_stop(fleet.app, device).await;
  if fleet.devices.mark_stopping(&device.id)? {
    fleet.announce(&device.id);
  }

  for sibling in siblings(&device.id) {
    stop_instance(fleet, &sdk_path, &sibling).await;
  }

  let dead = resume::saves_a_dead_guest(&sdk_path, device).await;
  let recordings = crate::capture::record::finish_for_device(device).await;
  if recordings > 0 {
    log::info!(
      "finished {recordings} recording(s) of {} before it stopped",
      device.display_name
    );
  }

  let stopped = {
    let device_id = device.id.clone();
    let instance_id = device.instance_id.clone();
    let port = device.port;
    tauri::async_runtime::spawn_blocking(move || {
      teardown::for_device(&device_id, &instance_id, port)
    })
    .await
    .unwrap_or_default()
  };
  if !stopped.is_empty() {
    log::info!("{} stopped: {stopped}", device.display_name);
  }

  let outcome = fleet
    .emulator
    .stop(
      &sdk_path,
      &device.instance_id,
      device.port,
      &device.avd_name,
    )
    .await;
  if dead {
    resume::drop_state(&fleet.devices.devices_dir, device);
  }
  // A device started by a fan-out is in the instance list too. Left there, a
  // later start, wipe or fan-out reads it as still running.
  if let Some(record) = instances::forget(&device.instance_id) {
    instances::announce(fleet.app, &record, false);
  }

  fleet.devices.mark_stopped(&device.id)?;
  if let Some(app) = fleet.app {
    crate::runtime::watcher::forget_probe_history(app, &device.id);
  }
  fleet.announce(&device.id);
  Ok(outcome)
}

/// Stop only the read-only fan-out instances of a device, for a device whose
/// own emulator is not running.
pub async fn stop_siblings(
  fleet: &Fleet<'_>,
  device_id: &str,
) -> Vec<(InstanceRecord, StopOutcome)> {
  let Some(sdk_path) = crate::sdk::detect_sdk() else {
    return Vec::new();
  };
  let mut stopped = Vec::new();
  for sibling in siblings(device_id) {
    let outcome = stop_instance(fleet, &sdk_path, &sibling).await;
    stopped.push((sibling, outcome));
  }
  stopped
}

/// Stop one read-only fan-out instance.
pub async fn stop_instance(
  fleet: &Fleet<'_>,
  sdk_path: &Path,
  record: &InstanceRecord,
) -> StopOutcome {
  let stopped = {
    let device_id = record.device_id.clone();
    let instance_id = record.instance_id.clone();
    let port = record.console_port;
    tauri::async_runtime::spawn_blocking(move || {
      teardown::for_instance(&device_id, &instance_id, port)
    })
    .await
    .unwrap_or_default()
  };
  if !stopped.is_empty() {
    log::info!("instance {} stopped: {stopped}", record.instance_id);
  }
  let outcome = fleet
    .emulator
    .stop(
      sdk_path,
      &record.instance_id,
      record.console_port,
      &record.avd_name,
    )
    .await;
  instances::forget(&record.instance_id);
  instances::announce(fleet.app, record, false);
  outcome
}

/// A read-only instance whose emulator exited on its own: take it out of the
/// list and give its port back. Called by the watcher.
pub fn instance_exited(app: &AppHandle, instance_id: &str) {
  let Some(record) = instances::forget(instance_id) else {
    return;
  };
  let stopped = teardown::for_instance(&record.device_id, &record.instance_id, record.console_port);
  if !stopped.is_empty() {
    log::info!("instance {} exited, stopped: {stopped}", record.instance_id);
  }
  if let Some(emulator) = app.try_state::<crate::emulator::EmulatorStore>() {
    emulator.ports.release(record.console_port);
  }
  instances::announce(Some(app), &record, false);
}

/// The read-only instances of a device, from the instance list.
fn siblings(device_id: &str) -> Vec<InstanceRecord> {
  instances::list_for_device(device_id)
    .into_iter()
    .filter(|record| record.role.is_read_only())
    .collect()
}

/// The sentence for a stop that ended with `outcome`. Pure.
pub fn describe(device: &Device, outcome: &StopOutcome) -> Result<String, String> {
  match outcome {
    StopOutcome::Killed => Ok(format!("{} was stopped.", device.display_name)),
    StopOutcome::NotRunning => Ok(format!(
      "{} was not running; its record was cleared.",
      device.display_name
    )),
    StopOutcome::Foreign { found } => Err(format!(
      "Port {} now belongs to {found}, not {}. Nothing was stopped; the record was cleared.",
      device.port, device.avd_name
    )),
  }
}

#[cfg(test)]
mod tests {
  use super::describe;
  use crate::device::Device;
  use crate::emulator::StopOutcome;

  #[test]
  fn a_stop_says_what_happened() {
    let device = Device {
      display_name: "Pixel".to_string(),
      avd_name: "emufleet_a".to_string(),
      port: 5554,
      ..Device::default()
    };
    assert_eq!(
      describe(&device, &StopOutcome::Killed),
      Ok("Pixel was stopped.".to_string())
    );
    let foreign = describe(
      &device,
      &StopOutcome::Foreign {
        found: "Other".to_string(),
      },
    )
    .expect_err("a foreign port is an error");
    assert!(
      foreign.contains("5554") && foreign.contains("Other"),
      "{foreign}"
    );
  }
}
