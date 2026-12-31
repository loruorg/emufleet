//! "Check this computer": what setup can learn before anything is downloaded.
//!
//! Before the emulator is installed, the checks are the operating system and
//! CPU, the hypervisor where the OS can say without the emulator, the memory,
//! and the free disk for the planned downloads. The GPU needs the emulator's
//! own probe, so setup reports it after the install.

use crate::avd::limits;
use crate::avd_manager::DATA_PARTITION_BYTES;
use crate::hostcheck::accel::{self, AccelState, AccelVerdict};
use crate::sdk::installer;
use crate::sdk::repository::{HostArch, HostOs, offline_host_support};

/// Less memory than this can hardly run one device next to the host.
pub const MIN_HOST_RAM_MB: u32 = 4096;
/// Less memory than this runs one device, slowly.
pub const LOW_HOST_RAM_MB: u32 = 8192;

/// What the check found. A blocker stops setup; a warning does not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Readiness {
  pub blockers: Vec<String>,
  pub warnings: Vec<String>,
  /// One of the blockers is a CPU without hardware virtualization.
  pub no_acceleration: bool,
}

/// The memory warning. Memory never blocks setup or a start. Pure.
pub fn memory_note(host_ram_mb: Option<u32>) -> Option<String> {
  match host_ram_mb {
    Some(ram) if ram < MIN_HOST_RAM_MB => Some(format!(
      "This computer has {} of memory. A device needs about {} on the host, so it can be very slow or fail to start.",
      installer::format_bytes(u64::from(ram) * 1024 * 1024),
      installer::format_bytes(u64::from(MIN_HOST_RAM_MB) * 1024 * 1024)
    )),
    Some(ram) if ram < LOW_HOST_RAM_MB => Some(format!(
      "This computer has {} of memory. One device runs, but slowly.",
      installer::format_bytes(u64::from(ram) * 1024 * 1024)
    )),
    Some(_) => None,
    None => Some("The memory of this computer could not be read.".to_string()),
  }
}

/// The hypervisor verdict as a blocker or a warning. Pure.
pub fn hypervisor_note(verdict: &AccelVerdict) -> Result<Option<String>, String> {
  match verdict.state {
    AccelState::Accelerated => Ok(None),
    AccelState::NotAccelerated => Err(verdict.reason.clone()),
    AccelState::Unknown => Ok(Some(verdict.reason.clone())),
  }
}

/// What the emulator wants free before the first start of a new device: its
/// user data and a fifth more.
pub const NEW_DEVICE_BYTES: u64 = DATA_PARTITION_BYTES / 10 * 12;

/// About what the first setup downloads, for a check without a network.
pub const TYPICAL_DOWNLOAD_BYTES: u64 = 2_300_000_000;

/// The free disk that setup needs for `download_bytes` of archives, and for
/// the first start of the device it makes. The archives are gone by then. Pure.
pub fn disk_need(download_bytes: u64, new_device: bool) -> u64 {
  let install = installer::required_free_bytes(download_bytes, false);
  if new_device {
    install.max(installer::estimated_extracted_bytes(download_bytes) + NEW_DEVICE_BYTES)
  } else {
    install
  }
}

/// The free-disk verdict for [`disk_need`]. Pure.
pub fn disk_note(
  free_bytes: Option<u64>,
  download_bytes: u64,
  new_device: bool,
) -> Result<(), String> {
  let needed = disk_need(download_bytes, new_device);
  match free_bytes {
    Some(free) if free < needed => Err(format!(
      "{} about {} of free disk and this disk has {}.",
      if new_device {
        "Setup and the first device need"
      } else {
        "Setup needs"
      },
      installer::format_bytes(needed),
      installer::format_bytes(free)
    )),
    _ => Ok(()),
  }
}

/// macOS answers the hypervisor question without the emulator.
#[cfg(target_os = "macos")]
fn hypervisor() -> Option<AccelVerdict> {
  Some(mac_hypervisor())
}

#[cfg(target_os = "macos")]
fn mac_hypervisor() -> AccelVerdict {
  let output = crate::runtime::proc::hidden_command("sysctl")
    .args(["-n", "kern.hv_support"])
    .output();
  let answer = output
    .ok()
    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
  match answer.as_deref() {
    Some("1") => AccelVerdict {
      state: AccelState::Accelerated,
      hypervisor: Some("Hypervisor.framework".to_string()),
      reason: "Hypervisor.framework is available.".to_string(),
      check_code: None,
      check_message: None,
    },
    Some("0") => AccelVerdict {
      state: AccelState::NotAccelerated,
      hypervisor: None,
      reason: "This Mac has no Hypervisor.framework support, so the emulator cannot run."
        .to_string(),
      check_code: None,
      check_message: None,
    },
    _ => accel::detect(&[]),
  }
}

/// Linux reads `/dev/kvm`. Windows needs the emulator's own check, so it is
/// asked only when the emulator is already installed: `None` until then.
#[cfg(not(target_os = "macos"))]
fn hypervisor() -> Option<AccelVerdict> {
  let sdk = crate::paths::sdk_dir();
  if !hypervisor_askable(&sdk) {
    return None;
  }
  let outcomes = accel::run_emulator_check(&sdk, &["accel", "hyper-v"]).unwrap_or_default();
  Some(accel::detect(&outcomes))
}

/// Whether this host can judge the hypervisor with the SDK at `sdk`. Linux
/// never needs the emulator. Windows needs `emulator-check`: asked before the
/// install, it gave "could not run emulator-check, x86 emulators may be
/// extremely slow", and setup kept that note after the install had found
/// WHPX.
#[cfg(not(target_os = "macos"))]
fn hypervisor_askable(sdk: &std::path::Path) -> bool {
  !cfg!(windows) || accel::emulator_check_path(sdk).is_file()
}

/// Every check that needs no download.
pub fn check_offline() -> Readiness {
  let mut readiness = Readiness::default();
  let support = offline_host_support(HostOs::current(), HostArch::current());
  readiness.blockers.extend(support.blockers);
  readiness.warnings.extend(support.warnings);
  match hypervisor().as_ref().map(hypervisor_note) {
    Some(Ok(Some(warning))) => readiness.warnings.push(warning),
    None | Some(Ok(None)) => {}
    Some(Err(blocker)) => {
      readiness.blockers.push(blocker);
      readiness.no_acceleration = true;
    }
  }
  readiness
    .warnings
    .extend(memory_note(limits::host_ram_mb()));
  readiness
}

#[cfg(test)]
mod tests {
  use super::*;

  fn verdict(state: AccelState) -> AccelVerdict {
    AccelVerdict {
      state,
      hypervisor: None,
      reason: "why".to_string(),
      check_code: None,
      check_message: None,
    }
  }

  #[test]
  fn no_hypervisor_stops_setup_and_an_unknown_one_does_not() {
    assert_eq!(hypervisor_note(&verdict(AccelState::Accelerated)), Ok(None));
    assert_eq!(
      hypervisor_note(&verdict(AccelState::NotAccelerated)),
      Err("why".to_string())
    );
    assert_eq!(
      hypervisor_note(&verdict(AccelState::Unknown)),
      Ok(Some("why".to_string()))
    );
  }

  #[test]
  fn memory_is_judged_against_one_device() {
    assert!(memory_note(Some(2048)).is_some_and(|note| note.contains("fail to start")));
    assert!(memory_note(Some(6144)).is_some_and(|note| note.contains("slowly")));
    assert_eq!(memory_note(Some(32_768)), None);
    assert!(memory_note(None).is_some());
  }

  #[test]
  fn the_disk_must_hold_the_downloads_and_what_they_unpack_to() {
    let archives = 1_900_000_000;
    assert!(disk_note(Some(2_000_000_000), archives, false).is_err());
    assert!(disk_note(Some(100_000_000_000), archives, false).is_ok());
    assert!(
      disk_note(None, archives, true).is_ok(),
      "unknown free space passes"
    );
  }

  #[test]
  fn the_first_device_needs_disk_too() {
    let archives = TYPICAL_DOWNLOAD_BYTES;
    // Enough to install, and the emulator then refuses to start the device.
    let free = Some(13_085_000_000);
    assert!(disk_note(free, archives, false).is_ok());
    let note = disk_note(free, archives, true).expect_err("too small for the device");
    assert!(
      note.starts_with("Setup and the first device need about 12.8 GB"),
      "{note}"
    );
    assert_eq!(disk_need(0, true), NEW_DEVICE_BYTES);
    assert_eq!(disk_need(0, false), 0);
  }

  #[cfg(not(target_os = "macos"))]
  #[test]
  fn windows_asks_the_hypervisor_only_once_the_emulator_is_there() {
    let sdk = tempfile::tempdir().expect("tempdir");
    assert_eq!(hypervisor_askable(sdk.path()), !cfg!(windows));
    let check = accel::emulator_check_path(sdk.path());
    std::fs::create_dir_all(check.parent().expect("parent")).expect("mkdir");
    std::fs::write(&check, b"").expect("write");
    assert!(hypervisor_askable(sdk.path()));
  }

  #[test]
  fn the_offline_check_runs() {
    let readiness = check_offline();
    assert!(readiness.blockers.iter().all(|b| !b.is_empty()));
  }
}
