//! Emulator console commands.
//!
//! The real work is in [`crate::console`], which knows nothing about Tauri.
//! This module only resolves a device id to a console target and hands the
//! result back.
//!
//! Every command here is an `async fn`. A plain `pub fn` marked
//! `#[tauri::command]` runs inline on the IPC thread, and a console call waits
//! on a socket — a single unreachable emulator would freeze the window.
//!
//! There is deliberately **no** command that takes a command string. The
//! frontend sends a [`Verb`], which is a tagged union mirrored in
//! `src/types/console.ts`, so an unknown verb fails to deserialize at the
//! boundary instead of becoming a silent `KO:` on a user's machine.

use crate::console::{
  Capabilities, ConsoleError, ConsoleErrorKind, ConsoleReply, ConsoleTarget, Verb, pool,
};
use crate::device::{Device, DeviceStore};
use crate::sdk;
use tauri::State;

/// Turn a device id into something the pool can reach.
///
/// Refuses a device that is not up rather than letting the pool discover it as
/// a connection failure: "Pixel 8 is not running" is an answer a user can act
/// on, and "could not reach the console on port 0" is not.
fn resolve(id: &str, devices: &DeviceStore) -> Result<ConsoleTarget, ConsoleError> {
  let device: Device = devices.get(id).ok_or_else(|| {
    ConsoleError::new(
      ConsoleErrorKind::Unreachable,
      "that device is not in the catalog".to_string(),
    )
  })?;
  if !device.status.is_active() || device.port == 0 {
    return Err(ConsoleError::new(
      ConsoleErrorKind::Unreachable,
      format!("{} is not running", device.display_name),
    ));
  }
  Ok(ConsoleTarget {
    instance_id: device.instance_id,
    port: device.port,
    // The fallback transport is optional: without an SDK there is no adb, and
    // the pool then reports that instead of pretending it could retry.
    adb_path: sdk::detect_sdk().map(|sdk| sdk::get_adb_path(&sdk)),
  })
}

/// Run one typed verb against a device's console.
///
/// The reply carries which transport served it, so a diagnostics view can show
/// that a device is on the slower `adb emu` path because its token file could
/// not be read.
///
/// Refuses a verb this emulator build does not have, so the caller gets a
/// sentence naming the missing command rather than a bare `KO:`.
#[tauri::command]
pub async fn console_send(
  device_id: String,
  verb: Verb,
  devices: State<'_, DeviceStore>,
) -> Result<ConsoleReply, ConsoleError> {
  let target = resolve(&device_id, &devices)?;
  let pool = pool();
  if let Some(refusal) = pool.capabilities(&target).await.refusal(&verb) {
    return Err(ConsoleError::new(ConsoleErrorKind::Unsupported, refusal));
  }
  pool.execute(&target, &verb).await
}

/// The console verbs this device's emulator build offers.
///
/// Discovered once per build and cached for the session, so a feature can grey
/// itself out with a reason instead of failing when a user presses the button.
#[tauri::command]
pub async fn console_verbs(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<Capabilities, ConsoleError> {
  let target = resolve(&device_id, &devices)?;
  Ok(pool().capabilities(&target).await)
}

/// Check that a device's console is answering.
///
/// `ping` is the cheapest verb there is and changes nothing, so this is safe to
/// poll. Returns the transport that answered.
#[tauri::command]
pub async fn console_ping(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<ConsoleReply, ConsoleError> {
  let target = resolve(&device_id, &devices)?;
  pool().execute(&target, &Verb::Ping).await
}

#[cfg(test)]
mod tests {
  use super::resolve;
  use crate::console::ConsoleErrorKind;
  use crate::device::{Device, DeviceStatus, DeviceStore};

  fn store_with(device: Device) -> (DeviceStore, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    store.insert(device).expect("insert");
    (store, dir)
  }

  fn running() -> Device {
    Device {
      id: "dev-1".to_string(),
      display_name: "Pixel 8".to_string(),
      avd_name: "Pixel_8".to_string(),
      instance_id: "Pixel_8#1".to_string(),
      status: DeviceStatus::Running,
      port: 5554,
      ..Device::default()
    }
  }

  #[test]
  fn a_running_device_resolves_to_its_instance_and_port() {
    let (store, _dir) = store_with(running());
    let target = resolve("dev-1", &store).expect("resolve");
    assert_eq!(target.instance_id, "Pixel_8#1");
    assert_eq!(target.port, 5554);
    assert_eq!(target.serial(), "emulator-5554");
  }

  #[test]
  fn an_unknown_device_is_refused() {
    let (store, _dir) = store_with(running());
    let error = resolve("nope", &store).expect_err("unknown");
    assert_eq!(error.kind, ConsoleErrorKind::Unreachable);
  }

  #[test]
  fn a_stopped_device_is_refused_by_name_not_by_port_zero() {
    let (store, _dir) = store_with(Device {
      status: DeviceStatus::Stopped,
      port: 0,
      ..running()
    });
    let error = resolve("dev-1", &store).expect_err("stopped");
    assert_eq!(error.kind, ConsoleErrorKind::Unreachable);
    assert!(
      error.message.contains("Pixel 8"),
      "the message should name the device: {}",
      error.message
    );
  }

  /// A record left `Running` by a crashed session can still carry a zero port.
  /// Connecting to port 0 is meaningless, so it is caught here.
  #[test]
  fn a_running_record_with_no_port_is_refused() {
    let (store, _dir) = store_with(Device {
      port: 0,
      ..running()
    });
    assert!(resolve("dev-1", &store).is_err());
  }

  /// A booting device already owns its console port and answers on it, which
  /// is exactly how the supervisor's own reconciliation probe works.
  #[test]
  fn a_booting_device_is_reachable() {
    let (store, _dir) = store_with(Device {
      status: DeviceStatus::Booting,
      ..running()
    });
    assert!(resolve("dev-1", &store).is_ok());
  }
}
