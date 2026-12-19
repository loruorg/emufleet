//! Renaming a device.
//!
//! The display name only. The AVD id, its folder and its files keep their
//! names, so a rename is safe while the device runs and costs one write of
//! `devices.json`.

use crate::device::{Device, DeviceStore};
use tauri::State;

/// The longest name the device screen and the fleet stage can set.
pub const MAX_NAME_CHARS: usize = 100;

/// A name as it will be stored: trimmed, not empty, not too long, and with
/// no control character.
pub fn validate_name(raw: &str) -> Result<String, String> {
  let name = raw.trim();
  if name.is_empty() {
    return Err("A device needs a name. Type one and try again.".to_string());
  }
  if name.chars().count() > MAX_NAME_CHARS {
    return Err(format!(
      "That name is longer than {MAX_NAME_CHARS} characters. Shorten it and try again."
    ));
  }
  if let Some(bad) = name.chars().find(|c| c.is_control()) {
    return Err(format!(
      "The name contains a control character ({bad:?}). Remove it and try again."
    ));
  }
  Ok(name.to_string())
}

/// Give a device a new display name, and return the changed record.
#[tauri::command]
pub async fn rename_device(
  id: String,
  name: String,
  devices: State<'_, DeviceStore>,
) -> Result<Device, String> {
  let name = validate_name(&name)?;
  let found = devices.mutate(&id, |device| device.display_name = name)?;
  if !found {
    return Err(format!(
      "There is no device called {id:?} in this fleet, so nothing was renamed."
    ));
  }
  devices
    .get(&id)
    .ok_or_else(|| format!("{id:?} was removed while it was being renamed."))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_name_is_trimmed_and_kept() {
    assert_eq!(validate_name("  Test phone ").as_deref(), Ok("Test phone"));
  }

  #[test]
  fn an_empty_name_is_refused() {
    assert!(validate_name("   ").is_err());
  }

  #[test]
  fn a_name_too_long_is_refused_and_the_limit_is_allowed() {
    assert!(validate_name(&"a".repeat(MAX_NAME_CHARS)).is_ok());
    let error = validate_name(&"a".repeat(MAX_NAME_CHARS + 1)).expect_err("too long");
    assert!(error.contains("100"), "{error}");
  }

  #[test]
  fn a_control_character_is_refused() {
    assert!(validate_name("a\nb").is_err());
    assert!(validate_name("a\u{0}b").is_err());
  }

  #[test]
  fn the_command_renames_only_the_display_name() {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    store
      .insert(Device {
        id: "a".to_string(),
        display_name: "Old".to_string(),
        avd_name: "emufleet_a".to_string(),
        ..Device::default()
      })
      .expect("insert");
    let found = store
      .mutate("a", |device| device.display_name = "New".to_string())
      .expect("write");
    assert!(found);
    let device = store.get("a").expect("record");
    assert_eq!(device.display_name, "New");
    assert_eq!(device.avd_name, "emufleet_a");
  }

  /// A `#[tauri::command] pub fn` runs on the IPC thread; this one writes a
  /// file, so it must stay `async`.
  #[test]
  fn the_command_is_async() {
    fn assert_async_3<A, B, C, F: std::future::Future>(_: fn(A, B, C) -> F) {}
    assert_async_3(rename_device);
  }
}
