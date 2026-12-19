//! Checks before a start, so a device that cannot start says why at once.
//!
//! Without them a full disk, a broken adb server or an AVD that another
//! emulator holds all ended the same way: a device that stayed "booting"
//! until the deadline. Free memory is not checked: the host can swap, so a
//! low reading must not block a start.

use crate::fleet::instances::{self, LockVerdict};
use crate::runtime::adb_server;
use std::path::Path;

/// The least free disk space a start needs: the emulator writes overlays,
/// and a Quick Boot save is about the size of the guest RAM.
pub const MIN_FREE_DISK: u64 = 2 * 1024 * 1024 * 1024;

/// What the checks need to know about the device.
pub struct Input<'a> {
  pub sdk_path: &'a Path,
  pub avd_dir: &'a Path,
  pub avd_name: &'a str,
  pub display_name: &'a str,
  /// False for a read-only fan-out instance, which does not need the AVD
  /// lock for itself.
  pub needs_lock: bool,
}

/// Run every check. The first that fails is the error.
pub async fn check(input: &Input<'_>) -> Result<(), String> {
  check_image(input.sdk_path, input.avd_dir, input.display_name)?;
  check_disk(
    crate::sdk::installer::free_space_bytes(input.avd_dir),
    input.display_name,
  )?;
  adb_server::ensure_running(input.sdk_path).await?;
  if input.needs_lock {
    check_lock(input.avd_dir, input.avd_name).await?;
  }
  Ok(())
}

/// Refuse a start when the system image of the device is not installed. The
/// emulator would exit at once with a path error. A device whose image
/// cannot be read from `config.ini` passes: the emulator then reports it.
fn check_image(sdk_path: &Path, avd_dir: &Path, name: &str) -> Result<(), String> {
  let Some(package) = crate::avd_manager::image_package_of(avd_dir) else {
    return Ok(());
  };
  let dir = crate::sdk::installer::install_target_dir(sdk_path, &package);
  image_verdict(dir.join("system.img").is_file(), &package, name)
}

/// Pure half of [`check_image`].
fn image_verdict(installed: bool, package: &str, name: &str) -> Result<(), String> {
  if installed {
    Ok(())
  } else {
    Err(format!(
      "{name} cannot start: its system image {package} is not installed. Download it in Images, then start again."
    ))
  }
}

/// Refuse a start when the disk is nearly full. Unknown free space passes.
/// Pure.
pub fn check_disk(free: Option<u64>, name: &str) -> Result<(), String> {
  match free {
    Some(free) if free < MIN_FREE_DISK => Err(format!(
      "The disk has {} free. {name} needs at least {} to start. Make space and try again.",
      crate::sdk::installer::format_bytes(free),
      crate::sdk::installer::format_bytes(MIN_FREE_DISK)
    )),
    _ => Ok(()),
  }
}

/// Refuse a start when another emulator has the AVD open, and clear a lock a
/// crash left behind.
async fn check_lock(avd_dir: &Path, avd_name: &str) -> Result<(), String> {
  let verdict = instances::inspect_locks(avd_dir, avd_name).await;
  match &verdict {
    LockVerdict::Held { detail, .. } => Err(detail.clone()),
    LockVerdict::Stale { .. } => {
      let removed = instances::recover(&verdict, false).map_err(|e| e.message)?;
      for path in removed {
        log::info!("removed the stale lock {}", path.display());
      }
      Ok(())
    }
    // An unproven lock is left to the emulator. If it is really held, the
    // emulator says so and exits, and its log shows the reason.
    LockVerdict::Clear | LockVerdict::Unproven { .. } => Ok(()),
  }
}

#[cfg(test)]
mod tests {
  #[test]
  fn a_missing_image_refuses_the_start_with_its_package() {
    assert!(
      super::image_verdict(
        true,
        "system-images;android-36;google_apis;arm64-v8a",
        "Pixel"
      )
      .is_ok()
    );
    let error = super::image_verdict(
      false,
      "system-images;android-36;google_apis;arm64-v8a",
      "Pixel",
    )
    .unwrap_err();
    assert!(error.contains("system-images;android-36;google_apis;arm64-v8a"));
    assert!(error.contains("Pixel"));
  }

  use super::{MIN_FREE_DISK, check_disk};

  #[test]
  fn a_nearly_full_disk_is_refused_with_the_numbers() {
    let error = check_disk(Some(512 * 1024 * 1024), "Pixel").expect_err("refused");
    assert!(error.contains("Pixel"), "{error}");
    assert!(error.contains("512.0 MB"), "{error}");
    assert!(check_disk(Some(MIN_FREE_DISK), "Pixel").is_ok());
    assert!(check_disk(None, "Pixel").is_ok(), "unknown passes");
  }
}
