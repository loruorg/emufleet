//! What this computer allows one new device: the RAM and core ceilings Create
//! offers before a device exists.

use crate::avd::limits;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct HostLimits {
  /// The most RAM one device may have here, in MB. `None` when the host's
  /// memory could not be read.
  pub ram_max_mb: Option<u32>,
  pub cores_max: u32,
  pub host_ram_mb: Option<u32>,
  pub host_threads: Option<u32>,
}

#[tauri::command]
pub fn host_limits_cmd() -> HostLimits {
  let host_ram_mb = limits::host_ram_mb();
  HostLimits {
    ram_max_mb: host_ram_mb.map(|ram| limits::host_ram_cap_mb(Some(ram))),
    cores_max: limits::max_cores(),
    host_ram_mb,
    host_threads: limits::host_threads(),
  }
}
