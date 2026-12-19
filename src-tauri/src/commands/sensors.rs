//! Sensor, rotation, posture and fingerprint commands.
//!
//! The work is in [`crate::widgets::sensors`], [`crate::widgets::posture`] and
//! [`crate::widgets::biometrics`], none of which know about Tauri. This module
//! resolves a device id to a console target and hands the result back.
//!
//! Every command is an `async fn`. A plain `pub fn` marked `#[tauri::command]`
//! runs inline on the IPC thread, and each of these waits on a socket — one
//! wedged emulator would freeze the window.

use crate::console::Transport;
use crate::console::verb::Posture;
use crate::console::{ConsoleError, ConsoleErrorKind, ConsoleTarget};
use crate::device::{Device, DeviceStore};
use crate::sdk;
use crate::widgets::biometrics::{self, FingerOutcome, MAX_ENROLLED_FINGERS};
use crate::widgets::posture::hinge::{PostureState, PostureTable};
use crate::widgets::posture::{self as posture_widget, FoldingSupport, Rotation, RotationState};
use crate::widgets::sensors::{self, SensorInfo, SensorReading};
use serde::Serialize;
use tauri::State;

/// Everything a device's sensor, rotation and folding panel needs, in one call.
///
/// Composed here rather than in either widget module so neither has to depend
/// on the other: [`crate::widgets::sensors`] reads the bank,
/// [`crate::widgets::posture`] interprets the hinge sensors in it, and this is
/// where the two meet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSensors {
  pub sensors: Vec<SensorInfo>,
  /// Whether the device can fold, its hinge sensors, and the postures the
  /// console accepts.
  pub folding: FoldingSupport,
  /// How many fingerprints a stock Android image lets a user enrol. An id above
  /// this cannot match, which is how a rejection is tested deliberately.
  pub max_enrolled_fingers: u32,
  /// Which transport answered. Diagnostics only.
  pub transport: Transport,
}

/// A device id resolved to something the console pool can reach, plus the name
/// to put in an error the user will read.
#[derive(Debug)]
struct Resolved {
  target: ConsoleTarget,
  name: String,
  avd_name: String,
}

/// Turn a device id into a console target.
///
/// Refuses a device that is not up rather than letting the pool discover it as
/// a connection failure. "Pixel 8 is not running" is actionable; "could not
/// reach the console on port 0" is not.
fn resolve(id: &str, devices: &DeviceStore) -> Result<Resolved, ConsoleError> {
  let device: Device = devices.get(id).ok_or_else(|| {
    ConsoleError::new(
      ConsoleErrorKind::Unreachable,
      "That device is not in the catalog.".to_string(),
    )
  })?;
  if !device.status.is_active() || device.port == 0 {
    return Err(ConsoleError::new(
      ConsoleErrorKind::Unreachable,
      format!(
        "{} is not running. Start it before changing its sensors.",
        device.display_name
      ),
    ));
  }
  Ok(Resolved {
    name: device.display_name,
    avd_name: device.avd_name,
    target: ConsoleTarget {
      instance_id: device.instance_id,
      port: device.port,
      // Without an SDK there is no adb, and the pool reports that rather than
      // pretending it could retry on the fallback transport.
      adb_path: sdk::detect_sdk().map(|sdk| sdk::get_adb_path(&sdk)),
    },
  })
}

/// Every sensor the running device reports, with its enabled state.
///
/// Read from the device rather than from a table. The list depends on the AVD's
/// `config.ini` and the emulator build — a live Pixel_9a reports nineteen
/// sensors, six more than the commonly quoted list — so a hardcoded set would
/// hide whatever a given image actually offers.
///
/// A `disabled` sensor is not a formatting detail: it answers
/// `KO: '<name>' sensor is disabled.` to both reads and writes, so the UI must
/// grey it out rather than offer a control that always fails.
///
/// The reply also carries the folding verdict, because it is derived from the
/// very same sensor list — a device is foldable exactly when a `hinge-angle*`
/// sensor is enabled — and because the Fold control must be disabled before a
/// user can press it. See [`fold_device`] for what pressing it costs otherwise.
#[tauri::command]
pub async fn list_sensors(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<DeviceSensors, ConsoleError> {
  let resolved = resolve(&device_id, &devices)?;
  let overview = sensors::list(&resolved.target, &resolved.name).await?;
  Ok(DeviceSensors {
    folding: posture_widget::folding_support(&overview.sensors),
    sensors: overview.sensors,
    max_enrolled_fingers: MAX_ENROLLED_FINGERS,
    transport: overview.transport,
  })
}

/// Read one sensor's current values.
#[tauri::command]
pub async fn get_sensor(
  device_id: String,
  name: String,
  devices: State<'_, DeviceStore>,
) -> Result<SensorReading, ConsoleError> {
  let resolved = resolve(&device_id, &devices)?;
  sensors::get(&resolved.target, &resolved.name, &name).await
}

/// Write one sensor's values, and return what the device reads back.
///
/// The reply is the post-write reading, not an acknowledgement, because
/// `sensor set` answers `OK` for a request it only partly honoured. Sending
/// fewer values than the sensor has sets the rest to zero, so the request is
/// checked against the device's own arity first and refused with a sentence
/// rather than silently flattening axes.
#[tauri::command]
pub async fn set_sensor(
  device_id: String,
  name: String,
  values: Vec<f64>,
  devices: State<'_, DeviceStore>,
) -> Result<SensorReading, ConsoleError> {
  let resolved = resolve(&device_id, &devices)?;
  sensors::set(&resolved.target, &resolved.name, &name, &values).await
}

/// Where the device faces, and what its screen shows.
///
/// The rotation comes from the `orientation` sensor and the screen from the
/// guest, so the panel opens on the device's state, not on a guess.
#[tauri::command]
pub async fn get_rotation(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<RotationState, ConsoleError> {
  let resolved = resolve(&device_id, &devices)?;
  posture_widget::read_rotation(&resolved.target, &resolved.name).await
}

/// Turn the device one quarter turn clockwise.
///
/// The only rotation primitive the emulator has: `help rotate` reads `rotate
/// the screen clockwise by 90 degrees`, and it takes no argument. The reply is
/// the resulting rotation, read back from the `orientation` sensor, and what
/// the guest screen shows. The screen can stay behind: `screen.kind` is then
/// `held`, with the reason.
#[tauri::command]
pub async fn rotate_device(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<RotationState, ConsoleError> {
  let resolved = resolve(&device_id, &devices)?;
  posture_widget::rotate_once(&resolved.target, &resolved.name).await
}

/// Put the screen into an absolute orientation.
///
/// Built from quarter turns, because there is no absolute verb: the device's
/// current rotation is read from the `orientation` sensor, the shortest
/// clockwise path is computed, and that many `rotate` commands are sent. Going
/// back one costs three forward turns; there is no counter-clockwise rotate.
///
/// This is the session's orientation only. The persistent default lives in
/// `config.ini` as `hw.initialOrientation`, which
/// `emulator/lib/hardware-properties.ini` constrains to `portrait, landscape`
/// — so the two reversed rotations cannot be persisted at all.
#[tauri::command]
pub async fn set_orientation(
  device_id: String,
  rotation: Rotation,
  devices: State<'_, DeviceStore>,
) -> Result<RotationState, ConsoleError> {
  let resolved = resolve(&device_id, &devices)?;
  posture_widget::set_rotation(&resolved.target, &resolved.name, rotation).await
}

/// Turn the device to the way its screen draws, when an app turned the
/// screen by itself. `seen` is what the last step saw; the view calls this
/// while it shows the device.
#[tauri::command]
pub async fn follow_screen(
  device_id: String,
  seen: Option<Rotation>,
  devices: State<'_, DeviceStore>,
) -> Result<posture_widget::Followed, ConsoleError> {
  let resolved = resolve(&device_id, &devices)?;
  posture_widget::follow_screen(&resolved.target, &resolved.name, seen).await
}

/// Turn on auto-rotate in the guest, so the screen follows the device.
///
/// An explicit action only. A turn never changes this guest setting on its
/// own; the UI offers it when a reply says the screen is held because
/// auto-rotate is off.
#[tauri::command]
pub async fn enable_auto_rotate(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<RotationState, ConsoleError> {
  let resolved = resolve(&device_id, &devices)?;
  posture_widget::enable_auto_rotate(&resolved.target, &resolved.name, &resolved.avd_name).await
}

/// The hinge angles of a foldable and the posture they make.
///
/// No console verb reports a posture, so it is read from the hinge sensors
/// and the AVD's own posture table. A phone answers with no hinges.
#[tauri::command]
pub async fn get_posture(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<PostureState, ConsoleError> {
  let resolved = resolve(&device_id, &devices)?;
  let table = PostureTable::load(&resolved.avd_name);
  posture_widget::read_posture(&resolved.target, &resolved.name, &table).await
}

/// Put a foldable into a named posture, and read the hinge back.
///
/// The five the emulator accepts are `closed`, `half-opened`, `opened`,
/// `flipped` and `tent`; anything else answers `KO: Posture <n> not supported`.
#[tauri::command]
pub async fn set_posture(
  device_id: String,
  posture: Posture,
  devices: State<'_, DeviceStore>,
) -> Result<PostureState, ConsoleError> {
  let resolved = resolve(&device_id, &devices)?;
  let table = PostureTable::load(&resolved.avd_name);
  posture_widget::set_posture(&resolved.target, &resolved.name, posture, &table).await
}

/// Fold the device, and read the hinge back.
///
/// Refused up front on a device with no enabled hinge sensor. That check is not
/// politeness: `fold` on a non-foldable returns **no reply at all** — not `OK`,
/// not `KO:` — and the console protocol is framed by that terminator, so the
/// read blocks until the deadline and then costs the device its pooled
/// connection as well.
#[tauri::command]
pub async fn fold_device(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<PostureState, ConsoleError> {
  let resolved = resolve(&device_id, &devices)?;
  let table = PostureTable::load(&resolved.avd_name);
  posture_widget::fold(&resolved.target, &resolved.name, &table).await
}

/// Unfold the device, and read the hinge back. Gated exactly as
/// [`fold_device`] is, and for the same reason.
#[tauri::command]
pub async fn unfold_device(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<PostureState, ConsoleError> {
  let resolved = resolve(&device_id, &devices)?;
  let table = PostureTable::load(&resolved.avd_name);
  posture_widget::unfold(&resolved.target, &resolved.name, &table).await
}

/// Hold a finger against the fingerprint sensor.
///
/// The finger stays down until [`remove_finger`] lifts it. `OK` from the
/// emulator means the event was delivered, never that the guest accepted it:
/// nothing happens unless the guest is at a fingerprint prompt, either during
/// enrolment or at an unlock. The UI copy says so.
#[tauri::command]
pub async fn touch_finger(
  device_id: String,
  finger_id: u32,
  devices: State<'_, DeviceStore>,
) -> Result<FingerOutcome, ConsoleError> {
  let resolved = resolve(&device_id, &devices)?;
  biometrics::touch(&resolved.target, &resolved.name, finger_id).await
}

/// Lift the finger off the fingerprint sensor.
///
/// Safe when nothing is touching, so it doubles as a reset.
#[tauri::command]
pub async fn remove_finger(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<FingerOutcome, ConsoleError> {
  let resolved = resolve(&device_id, &devices)?;
  biometrics::remove(&resolved.target, &resolved.name).await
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
  fn a_running_device_resolves_to_its_console_port() {
    let (store, _dir) = store_with(running());
    let resolved = resolve("dev-1", &store).expect("resolved");
    assert_eq!(resolved.target.port, 5554);
    assert_eq!(resolved.target.instance_id, "Pixel_8#1");
    assert_eq!(resolved.name, "Pixel 8");
  }

  #[test]
  fn an_unknown_device_is_unreachable_not_a_panic() {
    let (store, _dir) = store_with(running());
    let error = resolve("nope", &store).expect_err("should fail");
    assert_eq!(error.kind, ConsoleErrorKind::Unreachable);
  }

  #[test]
  fn a_stopped_device_is_named_in_its_own_refusal() {
    let (store, _dir) = store_with(Device {
      status: DeviceStatus::Stopped,
      port: 0,
      ..running()
    });
    let error = resolve("dev-1", &store).expect_err("should fail");
    assert_eq!(error.kind, ConsoleErrorKind::Unreachable);
    assert!(error.message.contains("Pixel 8"), "{}", error.message);
    assert!(error.message.contains("not running"), "{}", error.message);
  }

  #[test]
  fn a_device_marked_running_with_no_port_is_still_refused() {
    // A port of 0 means the pool has nothing to dial; catching it here gives a
    // sentence about the device instead of one about a socket.
    let (store, _dir) = store_with(Device {
      port: 0,
      ..running()
    });
    let error = resolve("dev-1", &store).expect_err("should fail");
    assert_eq!(error.kind, ConsoleErrorKind::Unreachable);
  }
}
