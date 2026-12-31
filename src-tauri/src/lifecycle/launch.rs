//! The one way an emulator starts.
//!
//! The Start button, a batch start and a fan-out all call [`launch`], so each
//! instance gets the same flags: the boot policy, a pending wipe, the device
//! settings, the network settings, the route, the sound setting and, for a
//! fan-out sibling, its own MAC address.

use super::{Fleet, preflight, resume};
use crate::device::Device;
use crate::emulator::{LaunchSpec, Launched};
use crate::fleet::instances::InstancePlan;
use crate::runtime::output;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// Which instance of the device starts.
#[derive(Debug, Clone, Copy)]
pub enum Role<'a> {
  /// The device's own, writable emulator. Its record goes to `Booting`.
  Primary,
  /// The device's own emulator, read-only so that fan-out siblings can run
  /// beside it. The emulator refuses a read-only instance while a writable
  /// one has the AVD ("run all emulators with -read-only flag"), so a fan-out
  /// starts every instance read-only. Its record goes to `Booting`.
  SharedPrimary,
  /// A read-only fan-out sibling. The device record is not touched.
  Sibling(&'a InstancePlan),
}

impl Role<'_> {
  /// True for the device's own emulator, the one its record follows.
  fn is_primary(self) -> bool {
    matches!(self, Self::Primary | Self::SharedPrimary)
  }
}

/// One start.
#[derive(Debug, Clone, Copy)]
pub struct Launch<'a> {
  pub device: &'a Device,
  pub role: Role<'a>,
  pub headless: bool,
}

/// What a start took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Started {
  pub instance_id: String,
  pub launched: Launched,
  pub log_path: PathBuf,
}

/// Start one emulator for a device.
pub async fn launch(fleet: &Fleet<'_>, request: Launch<'_>) -> Result<Started, String> {
  let sdk_path = crate::sdk::detect_sdk().ok_or("No Android SDK detected.")?;
  let device = request.device;
  let primary = request.role.is_primary();

  // The record as it is now, not as the caller read it: a start may have
  // landed in between.
  let current = fleet
    .devices
    .get(&device.id)
    .ok_or_else(|| format!("{} is no longer in the device list.", device.display_name))?;
  if primary && current.status.is_active() {
    return Err(format!("{} is already running.", device.display_name));
  }
  // A clone copies the AVD's disks, and an emulator that opens them during
  // the copy makes a broken clone. The claim is taken before the clone check,
  // and a clone takes its own claim before it checks for a start, so one of
  // the two always sees the other.
  let _claim = Claim::take(&device.id)?;
  if crate::fleet::clone::in_flight().contains(&device.id) {
    return Err(format!(
      "{} is being cloned. Wait for the clone to finish, then start it.",
      device.display_name
    ));
  }
  if crate::snapshot::archive::running(&device.id) {
    return Err(format!(
      "{} is being exported. Wait for the export to finish, then start it.",
      device.display_name
    ));
  }

  let avd_dir = fleet
    .devices
    .devices_dir
    .join(format!("{}.avd", device.avd_name));
  preflight::check(&preflight::Input {
    sdk_path: &sdk_path,
    avd_dir: &avd_dir,
    avd_name: &device.avd_name,
    display_name: &device.display_name,
    needs_lock: primary,
  })
  .await?;

  let instance_id = match request.role {
    Role::Primary | Role::SharedPrimary if current.instance_id.is_empty() => {
      crate::device::new_instance_id()
    }
    Role::Primary | Role::SharedPrimary => current.instance_id.clone(),
    Role::Sibling(plan) => plan.instance_id.clone(),
  };
  if primary {
    reclaim_leftover(fleet, &current).await;
    // The microphone is a `config.ini` key, so it is written before the
    // emulator reads the file. A sibling reads the same file.
    if let Err(error) = crate::avd_manager::apply_microphone(&avd_dir, current.microphone) {
      log::warn!(
        "could not set the microphone of {}: {error}",
        device.display_name
      );
    }
  }

  // A pending wipe waits for the next writable start: `-wipe-data` on a
  // read-only run would reset nothing that lasts.
  let (read_only, wipe) = match request.role {
    Role::Primary => (false, current.pending_wipe),
    Role::SharedPrimary | Role::Sibling(_) => (true, false),
  };
  let boot = crate::snapshot::LaunchPlan::new(&current.boot_policy, read_only, wipe);
  let mut extra_flags = flags(fleet, &current, request.role, &instance_id, wipe).await?;
  let log_path = match request.role {
    Role::Primary | Role::SharedPrimary => output::device_log(&device.id),
    Role::Sibling(plan) => output::instance_log(&device.id, plan.index),
  };
  let start = resume::Start::of(&boot, &avd_dir, &log_path);
  if start == resume::Start::Cold {
    log::warn!(
      "the saved state of {} is not whole, so it starts without it",
      device.id
    );
  }
  extra_flags.extend(start.flags().iter().map(ToString::to_string));

  let launched = fleet
    .emulator
    .start(LaunchSpec {
      sdk_path: &sdk_path,
      avd_name: &device.avd_name,
      instance_id: &instance_id,
      headless: request.headless,
      boot: &boot,
      extra_flags: &extra_flags,
      log_path: &log_path,
    })
    .inspect_err(|_| {
      crate::egress::release_instance(&device.id, &instance_id);
    })?;

  if primary {
    if let Some(app) = fleet.app {
      crate::runtime::watcher::forget_probe_history(app, &device.id);
    }
    if start == resume::Start::Resumes {
      resume::begin(&device.id, request.headless, log_path.clone());
    }
    // One write, carrying status, port, instance and boot clock together. The
    // wipe flag stays set until adb first answers: the emulator has taken
    // `-wipe-data` by then, and a start that fails before keeps the wipe.
    if let Err(error) = fleet.devices.mark_booting(
      &device.id,
      launched.console_port,
      &instance_id,
      chrono::Utc::now().to_rfc3339(),
      read_only,
    ) {
      fleet
        .emulator
        .stop(
          &sdk_path,
          &instance_id,
          launched.console_port,
          &device.avd_name,
        )
        .await;
      crate::egress::release_instance(&device.id, &instance_id);
      return Err(format!(
        "{} was started but its record could not be written ({error}), so it was stopped again.",
        device.display_name
      ));
    }
    fleet.announce(&device.id);
  }

  Ok(Started {
    instance_id,
    launched,
    log_path,
  })
}

/// Every flag after the fixed ones, in a fixed order.
async fn flags(
  fleet: &Fleet<'_>,
  device: &Device,
  role: Role<'_>,
  instance_id: &str,
  wipe: bool,
) -> Result<Vec<String>, String> {
  // A wipe resets the guest locale, so it has to be sent again.
  let applied_locale = if wipe {
    None
  } else {
    device.applied_locale.as_deref()
  };
  let mut flags = crate::devsettings::start_flags(&fleet.settings.get(&device.id), applied_locale);
  flags.extend(crate::nettools::record_launch(&device.id, instance_id));
  flags.extend(audio_flags(device));
  if let Role::Sibling(plan) = role {
    flags.extend(crate::fleet::instances::launch_args(plan));
  }
  // `-http-proxy` for a routed device, once its gateway listens. A device
  // whose gateway cannot start does not start: it must not go direct.
  flags.extend(crate::egress::prepare_launch(&device.id, instance_id).await?);
  Ok(flags)
}

/// `-no-audio` when the device's sound is off. Pure.
///
/// Without it the emulator holds the host sound output open from start to
/// stop, also when the guest plays nothing.
pub fn audio_flags(device: &Device) -> Vec<String> {
  if device.sound {
    Vec::new()
  } else {
    vec!["-no-audio".to_string()]
  }
}

/// Kill an emulator this app still holds for a device whose record is not
/// active. Only a handle that is there before the start is reclaimed; one
/// that appears later belongs to a start that runs at the same time, and the
/// emulator store refuses that start instead.
async fn reclaim_leftover(fleet: &Fleet<'_>, device: &Device) {
  let leftover = fleet.emulator.is_running_instance(&device.instance_id);
  let active_now = fleet
    .devices
    .get(&device.id)
    .is_some_and(|current| current.status.is_active());
  if may_reclaim(leftover, active_now)
    && fleet
      .emulator
      .kill_instance_async(&device.instance_id)
      .await
  {
    log::warn!(
      "reclaimed a leftover emulator process for {} before starting it again",
      device.display_name
    );
  }
}

/// Whether the emulator process a start found may be killed to make room.
/// Pure.
fn may_reclaim(leftover: bool, active_now: bool) -> bool {
  leftover && !active_now
}

/// Devices with a start in progress.
fn starting() -> &'static Mutex<HashSet<String>> {
  static STARTING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
  STARTING.get_or_init(Mutex::default)
}

/// True while a start of the device is in progress. A clone checks this
/// after it takes its own claim.
pub fn is_starting(device_id: &str) -> bool {
  starting()
    .lock()
    .map(|ids| ids.contains(device_id))
    .unwrap_or(false)
}

/// A start in progress, released on drop. Siblings of one device start one
/// after another, so one claim for each device is enough.
struct Claim(String);

impl Claim {
  fn take(device_id: &str) -> Result<Self, String> {
    let mut ids = starting().lock().map_err(|e| format!("start lock: {e}"))?;
    if !ids.insert(device_id.to_string()) {
      return Err("This device is already starting.".to_string());
    }
    Ok(Self(device_id.to_string()))
  }
}

impl Drop for Claim {
  fn drop(&mut self) {
    if let Ok(mut ids) = starting().lock() {
      ids.remove(&self.0);
    }
  }
}

#[cfg(test)]
mod tests {
  use super::{Claim, audio_flags, is_starting, may_reclaim};
  use crate::device::Device;

  #[test]
  fn sound_off_adds_no_audio_and_sound_on_adds_nothing() {
    let mut device = Device::default();
    assert!(device.sound, "sound is on by default");
    assert!(audio_flags(&device).is_empty());
    device.sound = false;
    assert_eq!(audio_flags(&device), vec!["-no-audio"]);
  }

  /// The recovery for a device whose record was settled while its emulator
  /// kept running, without letting one start kill another start's process.
  #[test]
  fn only_a_handle_that_predates_the_start_is_reclaimed() {
    assert!(may_reclaim(true, false));
    assert!(!may_reclaim(true, true));
    assert!(!may_reclaim(false, false));
    assert!(!may_reclaim(false, true));
  }

  #[test]
  fn a_device_can_have_one_start_at_a_time() {
    let first = Claim::take("claim-test").expect("first");
    assert!(is_starting("claim-test"));
    assert!(Claim::take("claim-test").is_err());
    drop(first);
    assert!(!is_starting("claim-test"));
    assert!(Claim::take("claim-test").is_ok());
  }
}
