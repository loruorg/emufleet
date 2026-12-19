//! Small device tools: shake, open a link, the camera sources, and the import
//! of photos and videos into the gallery.
//!
//! Each file holds one tool. The parsers and planners are pure; the `async`
//! functions are the only part that touches a device.

pub mod camera;
pub mod gallery;
pub mod link;
pub mod shake;

use crate::adb::serial::{self, Serial};
use crate::adb::{Adb, AdbError};
use crate::device::{Device, DeviceStatus, DeviceStore};

/// A running device and the adb path to it, or why there is none.
pub async fn adb_target(id: &str, devices: &DeviceStore) -> Result<(Device, Adb, Serial), String> {
  let device = devices.get(id).ok_or("Device not found")?;
  if device.status != DeviceStatus::Running {
    return Err(format!("{} is not running.", device.display_name));
  }
  let adb = Adb::detect().map_err(String::from)?;
  let serial = serial::resolve_device(&adb, &device)
    .await
    .map_err(|error| AdbError::from(error).to_string())?;
  Ok((device, adb, serial))
}
