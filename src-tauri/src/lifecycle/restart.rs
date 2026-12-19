//! Restart the guest of a running device.
//!
//! A guest reboot, not a new emulator: the device keeps its record, its
//! console port, its instance, its live screen and its route. The status goes
//! to `Booting` with a new boot clock, and the watcher moves it to `Running`
//! when the new boot passes its checks.

use super::Fleet;
use crate::device::{Device, DeviceStatus};
use crate::runtime::{port_pool, proc};
use std::time::Duration;

/// Deadline for `adb reboot`. It returns as soon as the guest takes the
/// request.
const REBOOT_TIMEOUT: Duration = Duration::from_secs(20);

/// Restart a device's guest.
pub async fn restart(fleet: &Fleet<'_>, device: &Device) -> Result<(), String> {
  if !may_restart(device.status) {
    return Err(format!(
      "{} is not running, so it cannot be restarted. Start it instead.",
      device.display_name
    ));
  }
  let sdk_path = crate::sdk::detect_sdk().ok_or("No Android SDK detected.")?;

  // A recording's file is in the guest, and a reboot loses it.
  crate::capture::record::finish_for_device(device).await;

  if let Some(app) = fleet.app {
    crate::runtime::watcher::begin_restart(app, &device.id);
  }
  let mut command = proc::hidden_command(crate::sdk::get_adb_path(&sdk_path));
  command
    .arg("-s")
    .arg(port_pool::serial_for(device.port))
    .arg("reboot");
  let output = proc::run_async(command, REBOOT_TIMEOUT)
    .await
    .map_err(|e| format!("Could not restart {}: {e}", device.display_name))?;
  if !output.success {
    return Err(format!(
      "{} refused the restart: {}",
      device.display_name, output.stdout
    ));
  }
  fleet
    .devices
    .mark_restarting(&device.id, chrono::Utc::now().to_rfc3339())?;
  fleet.announce(&device.id);
  Ok(())
}

/// A guest can restart while its emulator runs and no stop is in progress.
/// Pure.
pub fn may_restart(status: DeviceStatus) -> bool {
  matches!(
    status,
    DeviceStatus::Running | DeviceStatus::Booting | DeviceStatus::NotResponding
  )
}

#[cfg(test)]
mod tests {
  use super::may_restart;
  use crate::device::DeviceStatus;

  #[test]
  fn only_a_live_device_that_is_not_stopping_can_restart() {
    assert!(may_restart(DeviceStatus::Running));
    assert!(may_restart(DeviceStatus::Booting));
    assert!(may_restart(DeviceStatus::NotResponding));
    assert!(!may_restart(DeviceStatus::Stopping));
    assert!(!may_restart(DeviceStatus::Stopped));
    assert!(!may_restart(DeviceStatus::Error));
  }
}
