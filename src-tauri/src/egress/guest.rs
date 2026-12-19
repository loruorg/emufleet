//! Each routed guest's guards, kept in line with its route.
//!
//! [`refresh`] is safe to call at any moment and any number of times: as
//! soon as adb answers, after the boot, after a guest reboot or a snapshot
//! load, and after a route change or a check. The runs for one device go one
//! at a time, and the calls that arrive during a run fold into one more run.
//! Devices do not wait for each other.
//!
//! A run before the boot is complete applies what it can, then runs again
//! until the boot is complete: the settings provider answers late, and the
//! network daemon resets the firewall when it starts.

use super::guard;
use super::library::DnsBackup;
use super::model::{RouteCoverage, TcpCoverage};
use super::{library, runtime};
use crate::adb::{Adb, serial};
use crate::device::Device;
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// The longest wait for a guest to finish its boot.
const BOOT_WAIT: Duration = Duration::from_secs(300);
const RETRY_EVERY: Duration = Duration::from_secs(3);

/// A run that waits for the current one of the same device.
struct Again {
  device: Device,
  was_routed: bool,
}

/// Devices with a run in progress, and the run each one owes after it.
fn runs() -> MutexGuard<'static, HashMap<String, Option<Again>>> {
  static RUNS: OnceLock<Mutex<HashMap<String, Option<Again>>>> = OnceLock::new();
  RUNS
    .get_or_init(Mutex::default)
    .lock()
    .unwrap_or_else(|p| p.into_inner())
}

/// Bring the guest's guards in line with its route. `was_routed` makes a
/// direct device remove its guards even when no DNS backup is owed.
pub fn refresh(device: Device, was_routed: bool) {
  {
    let mut runs = runs();
    if let Some(owed) = runs.get_mut(&device.id) {
      let was_routed = was_routed || owed.as_ref().is_some_and(|again| again.was_routed);
      *owed = Some(Again { device, was_routed });
      return;
    }
    runs.insert(device.id.clone(), None);
  }
  tauri::async_runtime::spawn(async move {
    let mut next = Some(Again { device, was_routed });
    while let Some(Again { device, was_routed }) = next.take() {
      settle(&device, was_routed).await;
      let mut runs = runs();
      next = runs.get_mut(&device.id).and_then(Option::take);
      if next.is_none() {
        runs.remove(&device.id);
      }
    }
  });
}

/// A newer call for the device waits, so this run can stop early.
fn superseded(device_id: &str) -> bool {
  runs().get(device_id).is_some_and(Option::is_some)
}

/// Apply until the guest has booted, and once after that.
async fn settle(device: &Device, was_routed: bool) {
  let deadline = Instant::now() + BOOT_WAIT;
  while !apply(device, was_routed).await && Instant::now() < deadline && !superseded(&device.id) {
    tokio::time::sleep(RETRY_EVERY).await;
  }
}

/// One pass. True when the result is final: the guest had booted, or there
/// is nothing a later pass could do better.
async fn apply(device: &Device, was_routed: bool) -> bool {
  let (dns, backup) = library().read(|lib| {
    (
      lib
        .assignments
        .get(&device.id)
        .and_then(|route_id| lib.find(route_id))
        .map(|route| route.dns_through()),
      lib.dns_backups.get(&device.id).cloned(),
    )
  });
  if dns.is_none() && backup.is_none() && !was_routed {
    return true;
  }
  let Ok(adb) = Adb::detect() else {
    return true;
  };
  let serial = match serial::resolve_device(&adb, device).await {
    Ok(serial) => serial,
    Err(error) => {
      log::debug!("route guards for {}: {error}", device.display_name);
      return false;
    }
  };
  let booted = guard::boot_completed(&adb, &serial).await;
  let remaining = match dns {
    Some(dns) => {
      let outcome = guard::apply(&adb, &serial, dns, backup.clone()).await;
      runtime().set_coverage(
        &device.id,
        RouteCoverage {
          tcp: TcpCoverage::Route,
          dns: outcome.dns,
          udp: outcome.udp,
        },
      );
      outcome.backup
    }
    None => guard::remove(&adb, &serial, backup.clone()).await,
  };
  if remaining != backup {
    store_backup(&device.id, remaining);
  }
  booted
}

/// Apply the guards again when the guest lost the ones its coverage claims.
/// A reboot or a snapshot load takes them away without a word.
pub async fn look(device: &Device) {
  let Some(route) = runtime().snapshot(&device.id) else {
    return;
  };
  let claimed = route.coverage;
  if !claimed.guarded() {
    return;
  }
  let Ok(adb) = Adb::detect() else {
    return;
  };
  let Ok(serial) = serial::resolve_device(&adb, device).await else {
    return;
  };
  if !guard::intact(&adb, &serial, claimed.dns, claimed.udp).await {
    log::info!(
      "the route guards of {} were gone; applying them again",
      device.display_name
    );
    runtime().set_coverage(&device.id, RouteCoverage::TCP_ONLY);
    refresh(device.clone(), false);
  }
}

fn store_backup(device_id: &str, backup: Option<DnsBackup>) {
  let result = library().update(|lib| {
    match backup {
      Some(backup) => lib.dns_backups.insert(device_id.to_string(), backup),
      None => lib.dns_backups.remove(device_id),
    };
    Ok(())
  });
  if let Err(e) = result {
    log::warn!("could not record the DNS settings of {device_id}: {e}");
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn calls_during_a_run_fold_into_one_more_run() {
    let device = |name: &str| Device {
      id: "guest-test".into(),
      display_name: name.into(),
      ..Device::default()
    };
    runs().insert("guest-test".into(), None);
    refresh(device("first"), false);
    refresh(device("second"), true);
    refresh(device("third"), false);
    let owed = runs()
      .remove("guest-test")
      .flatten()
      .expect("one run is owed");
    assert_eq!(owed.device.display_name, "third", "the newest record wins");
    assert!(owed.was_routed, "a removal asked for is not lost");
  }
}
