//! Shake, open a link, the camera sources and the gallery import. The work is
//! in [`crate::extras`].

use crate::console::ConsoleTarget;
use crate::device::{DeviceStatus, DeviceStore};
use crate::extras::camera::{self, Cameras, Webcam};
use crate::extras::gallery::{self, Copied, ImportPlan};
use crate::extras::{adb_target, link, shake};
use crate::paths;
use crate::sdk;
use std::path::Path;
use tauri::State;

/// Shake a running device: a short accelerometer burst.
#[tauri::command]
pub async fn shake_device(id: String, devices: State<'_, DeviceStore>) -> Result<(), String> {
  let device = devices.get(&id).ok_or("Device not found")?;
  if device.status != DeviceStatus::Running || device.port == 0 {
    return Err(format!("{} is not running.", device.display_name));
  }
  if crate::vmstate::is_paused(&device) {
    return Err(format!(
      "{} is paused. Resume it first.",
      device.display_name
    ));
  }
  let target = ConsoleTarget {
    instance_id: device.instance_id.clone(),
    port: device.port,
    adb_path: sdk::detect_sdk().map(|sdk| sdk::get_adb_path(&sdk)),
  };
  shake::shake(&target, &device.display_name)
    .await
    .map_err(|error| error.message)
}

/// Open a URL or a deep link in a running device.
#[tauri::command]
pub async fn open_device_link(
  id: String,
  url: String,
  devices: State<'_, DeviceStore>,
) -> Result<(), String> {
  let checked = link::validate(&url)?;
  let (_, adb, serial) = adb_target(&id, &devices).await?;
  link::open(&adb, &serial, &checked).await
}

fn avd_dir(id: &str, devices: &DeviceStore) -> Result<std::path::PathBuf, String> {
  let device = devices.get(id).ok_or("Device not found")?;
  Ok(crate::avd::edit::avd_dir(
    &paths::devices_dir(),
    &device.avd_name,
  ))
}

/// The front and back camera sources of a device.
#[tauri::command]
pub async fn device_cameras(
  id: String,
  devices: State<'_, DeviceStore>,
) -> Result<Cameras, String> {
  let dir = avd_dir(&id, &devices)?;
  tauri::async_runtime::spawn_blocking(move || camera::read(&dir))
    .await
    .map_err(|error| error.to_string())?
}

/// Change the camera sources of a device. They apply at its next start.
#[tauri::command]
pub async fn set_device_cameras(
  id: String,
  cameras: Cameras,
  devices: State<'_, DeviceStore>,
) -> Result<Cameras, String> {
  let dir = avd_dir(&id, &devices)?;
  tauri::async_runtime::spawn_blocking(move || camera::write(&dir, &cameras))
    .await
    .map_err(|error| error.to_string())?
}

/// The host webcams the emulator can use.
#[tauri::command]
pub async fn list_webcams() -> Result<Vec<Webcam>, String> {
  let sdk_path = sdk::detect_sdk().ok_or("No Android SDK detected.")?;
  tauri::async_runtime::spawn_blocking(move || camera::list_webcams(&sdk_path))
    .await
    .map_err(|error| error.to_string())?
}

/// What a drop of host files copies: photos and videos to the gallery
/// folders, other files to Download. Apps are left to the installer.
#[tauri::command]
pub fn plan_media_import(paths: Vec<String>) -> ImportPlan {
  gallery::plan(&paths, Path::is_file)
}

/// Copy dropped host files to a running device, and tell its media scanner.
#[tauri::command]
pub async fn import_media(
  id: String,
  paths: Vec<String>,
  devices: State<'_, DeviceStore>,
) -> Result<Vec<Copied>, String> {
  let plan = gallery::plan(&paths, Path::is_file);
  if plan.items.is_empty() {
    return Ok(Vec::new());
  }
  let (_, adb, serial) = adb_target(&id, &devices).await?;
  Ok(gallery::import(&adb, &serial, &plan).await)
}
