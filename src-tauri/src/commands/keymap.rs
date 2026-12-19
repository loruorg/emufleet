//! The game controls command surface: keymap profiles, their file import and
//! export, and the app in the foreground. Input itself goes through the
//! normal input commands in [`super::stream`].

use crate::adb::QUICK_TIMEOUT;
use crate::adb::shell::{self, Quoting};
use crate::device::DeviceStore;
use crate::keymap::store::{self, store};
use crate::keymap::{self, Keymaps, Profile, Settings};
use crate::stream::driver::drivers;
use serde::Serialize;
use std::path::PathBuf;
use tauri::State;

/// The app in the foreground and the profile that matches it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Foreground {
  pub package: Option<String>,
  pub profile: Option<Profile>,
}

/// Every profile and the hint setting.
#[tauri::command]
pub async fn list_keymaps() -> Result<Keymaps, String> {
  Ok(store().all())
}

/// Add or replace a profile. Returns it as stored, with its id.
#[tauri::command]
pub async fn save_keymap(profile: Profile) -> Result<Profile, String> {
  store().save(profile, chrono::Utc::now().to_rfc3339())
}

#[tauri::command]
pub async fn delete_keymap(id: String) -> Result<(), String> {
  store().delete(&id)
}

#[tauri::command]
pub async fn set_keymap_settings(settings: Settings) -> Result<Settings, String> {
  store().set_settings(settings)
}

/// Write one profile to `path` as JSON.
#[tauri::command]
pub async fn export_keymap(id: String, path: PathBuf) -> Result<(), String> {
  let profile = store()
    .get(&id)
    .ok_or_else(|| "This profile was deleted.".to_string())?;
  tokio::task::spawn_blocking(move || store::export(&profile, &path))
    .await
    .map_err(|e| e.to_string())?
}

/// Read a profile from `path` and save it as a new profile. A profile with no
/// app is bound to `device_id`.
#[tauri::command]
pub async fn import_keymap(path: PathBuf, device_id: Option<String>) -> Result<Profile, String> {
  let profile = tokio::task::spawn_blocking(move || store::import(&path, device_id))
    .await
    .map_err(|e| e.to_string())??;
  store().save(profile, chrono::Utc::now().to_rfc3339())
}

/// The app in the foreground on a running device, and its profile.
///
/// One `dumpsys activity activities` filtered on the device, so only two
/// short lines come back. The UI asks every few seconds, and only while game
/// controls are on for a device that shows.
#[tauri::command]
pub async fn keymap_foreground(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<Foreground, String> {
  let device = devices
    .get(&device_id)
    .ok_or_else(|| format!("There is no device {device_id}."))?;
  let config = devices
    .devices_dir
    .join(format!("{}.avd", device.avd_name))
    .join("config.ini");
  let driver = drivers().for_device(&device, &config).await?;
  let injector = driver.injector();
  let args = [
    "dumpsys activity activities | grep -E 'topResumedActivity|mResumedActivity' | head -n 2"
      .to_string(),
  ];
  let captured = shell::run(
    injector.adb(),
    injector.serial(),
    &args,
    Quoting::Raw,
    QUICK_TIMEOUT,
  )
  .await
  .map_err(|e| e.to_string())?;
  let package = keymap::focused_package(&captured.stdout_text());
  let profile = keymap::pick(&store().all().profiles, &device_id, package.as_deref()).cloned();
  Ok(Foreground { package, profile })
}
