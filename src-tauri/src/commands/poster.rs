//! The picture a device comes back to, shown until its first live frame.
//!
//! A device that boots from a snapshot returns to the screen saved in it, and
//! the emulator keeps that screen as `screenshot.png` in the snapshot folder.
//! Showing it while the device boots puts the right picture on the glass
//! seconds before the first capture can.

use crate::avd::edit::avd_dir;
use crate::device::{Device, DeviceStore};
use crate::snapshot::QUICKBOOT_SNAPSHOT;
use crate::snapshot::policy::BootPolicy;
use crate::snapshot::store::snapshots_dir;
use std::path::PathBuf;
use tauri::State;
use tauri::ipc::Response;

/// The snapshot a device's next boot loads, when it loads one.
fn boot_snapshot(device: &Device) -> Option<&str> {
  if device.pending_wipe {
    // A factory reset boots from nothing.
    return None;
  }
  match &device.boot_policy {
    BootPolicy::ColdBoot => None,
    BootPolicy::QuickBoot => Some(QUICKBOOT_SNAPSHOT),
    BootPolicy::NamedSnapshot { name } => Some(name),
  }
}

/// Where that snapshot's screenshot is. A name that is not a plain folder
/// name is refused, so no path can leave the snapshots folder.
fn poster_path(devices_dir: &std::path::Path, device: &Device) -> Option<PathBuf> {
  let name = boot_snapshot(device)?;
  if name.is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
    return None;
  }
  Some(
    snapshots_dir(&avd_dir(devices_dir, &device.avd_name))
      .join(name)
      .join("screenshot.png"),
  )
}

/// The PNG of the screen the device's boot snapshot holds, as raw bytes.
/// Empty when the device boots cold or the snapshot has no screenshot.
#[tauri::command]
pub async fn device_poster(
  id: String,
  devices: State<'_, DeviceStore>,
) -> Result<Response, String> {
  let device = devices
    .get(&id)
    .ok_or_else(|| format!("There is no device called {id:?} in this fleet."))?;
  let Some(path) = poster_path(&devices.devices_dir, &device) else {
    return Ok(Response::new(Vec::new()));
  };
  let bytes = tokio::fs::read(&path).await.unwrap_or_default();
  let is_png = bytes.starts_with(crate::adb::shell::PNG_MAGIC);
  Ok(Response::new(if is_png { bytes } else { Vec::new() }))
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::path::Path;

  fn device(policy: BootPolicy) -> Device {
    Device {
      id: "a".to_string(),
      avd_name: "emufleet_a".to_string(),
      boot_policy: policy,
      ..Device::default()
    }
  }

  #[test]
  fn a_cold_boot_has_no_poster() {
    assert_eq!(
      poster_path(Path::new("/d"), &device(BootPolicy::ColdBoot)),
      None
    );
  }

  #[test]
  fn quick_boot_shows_the_quick_boot_snapshot() {
    assert_eq!(
      poster_path(Path::new("/d"), &device(BootPolicy::QuickBoot)),
      Some(PathBuf::from(
        "/d/emufleet_a.avd/snapshots/default_boot/screenshot.png"
      ))
    );
  }

  #[test]
  fn a_named_snapshot_shows_its_own_picture() {
    let named = device(BootPolicy::NamedSnapshot {
      name: "clean".to_string(),
    });
    assert_eq!(
      poster_path(Path::new("/d"), &named),
      Some(PathBuf::from(
        "/d/emufleet_a.avd/snapshots/clean/screenshot.png"
      ))
    );
  }

  #[test]
  fn a_name_that_leaves_the_folder_is_refused() {
    for name in ["../x", "a/b", "..", ""] {
      let named = device(BootPolicy::NamedSnapshot {
        name: name.to_string(),
      });
      assert_eq!(poster_path(Path::new("/d"), &named), None, "{name}");
    }
  }

  #[test]
  fn a_pending_wipe_has_no_poster() {
    let mut wiped = device(BootPolicy::QuickBoot);
    wiped.pending_wipe = true;
    assert_eq!(poster_path(Path::new("/d"), &wiped), None);
  }
}
