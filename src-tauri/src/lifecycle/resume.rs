//! A start from the Quick Boot state, and what happens when it goes wrong.
//!
//! The emulator saves the RAM of the guest when it exits and loads it at the
//! next start. Two things can go wrong, and neither may keep the user from
//! the device:
//!
//! - The save did not end: the emulator was killed, or it gave up. Its log
//!   says when a save is whole, and only such a state is loaded ([`flags`]).
//! - The guest stands still after the load. The emulator lives and shows the
//!   last picture, but nothing in the guest answers. The device then starts
//!   again without the state ([`start_cold`]). A stop would save that guest
//!   once more and each later start would stand still too, so the state of a
//!   guest that does not answer is removed after its stop ([`drop_state`]).
//!
//! What apps wrote is on the disks of the device. A cold start keeps it.

use super::{Fleet, launch, stop};
use crate::device::{self, Device, DeviceStatus};
use crate::runtime::output;
use crate::snapshot::{BootPolicy, LaunchPlan, QUICKBOOT_SNAPSHOT, store};
use crate::{console, emulator};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use tauri::AppHandle;

/// How long a guest may take to pass its boot checks once its state is
/// loaded. It was up when it was saved, so it needs about a second. The time
/// of the load itself, which a slow disk makes long, does not count.
pub const ANSWER_DEADLINE: Duration = Duration::from_secs(20);

/// The emulator's words after a whole save, before the name.
const SAVED: &str = "Saving snapshot";
/// Deadline for the question which state the emulator has loaded.
const CONSOLE_TIMEOUT: Duration = Duration::from_secs(2);

/// A boot that loads a state.
#[derive(Debug)]
struct Resume {
  /// How the start was asked for, so that the cold start is the same.
  headless: bool,
  /// When the emulator first said that it has the state.
  loaded_at: Option<Instant>,
}

static RESUMES: LazyLock<Mutex<HashMap<String, Resume>>> = LazyLock::new(Mutex::default);
static STARTING_AGAIN: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

fn state_dir(avd_dir: &Path) -> PathBuf {
  store::snapshots_dir(avd_dir).join(QUICKBOOT_SNAPSHOT)
}

/// True when a log says that the Quick Boot state was saved. The line ends
/// with the time it took, so it is there only after the save. Pure.
fn says_saved(log: &str) -> bool {
  let name = format!("'{QUICKBOOT_SNAPSHOT}'");
  log.lines().any(|line| {
    line
      .split_once(SAVED)
      .is_some_and(|(_, rest)| rest.trim_start().starts_with(&name) && rest.ends_with("ms"))
  })
}

/// True when the state on the disk may start the device, by the log of the
/// run that wrote it. A device without a log came from another place, such as
/// a clone or an import, and its state was whole when it was copied. Pure.
fn is_whole(last_log: Option<&str>) -> bool {
  last_log.is_none_or(says_saved)
}

/// Does this start load a state?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
  /// The plan loads none, or there is none.
  Other,
  Resumes,
  /// There is a state, but it is not whole.
  Cold,
}

impl Start {
  /// What a start with `plan` does. Read before the start, which begins a new
  /// log at `log`.
  pub fn of(plan: &LaunchPlan, avd_dir: &Path, log: &Path) -> Self {
    if plan.effective != BootPolicy::QuickBoot || !state_dir(avd_dir).is_dir() {
      Self::Other
    } else if is_whole(output::tail(log).as_deref()) {
      Self::Resumes
    } else {
      Self::Cold
    }
  }

  /// The flags for the emulator. It still saves a new state when it exits.
  pub fn flags(self) -> &'static [&'static str] {
    match self {
      Self::Other | Self::Resumes => &[],
      Self::Cold => &["-no-snapshot-load"],
    }
  }
}

/// Watch a boot that loads a state.
pub fn begin(device_id: &str, headless: bool) {
  if let Ok(mut resumes) = RESUMES.lock() {
    let resume = Resume {
      headless,
      loaded_at: None,
    };
    resumes.insert(device_id.to_string(), resume);
  }
}

/// The boot is over, one way or the other.
pub fn end(device_id: &str) -> bool {
  take(device_id).is_some()
}

fn take(device_id: &str) -> Option<Resume> {
  RESUMES.lock().ok()?.remove(device_id)
}

/// How long the guest of a boot has been up since its state was loaded.
/// `None` for a cold boot, and while the state loads.
pub fn loaded_for(device_id: &str) -> Option<Duration> {
  let resumes = RESUMES.lock().ok()?;
  resumes.get(device_id)?.loaded_at.map(|at| at.elapsed())
}

/// Ask the emulator of a watched boot if it has the state now. Its log says
/// so too, but with the emulator's own window it is written in blocks, and
/// the line is there only much later.
pub async fn look(device: &Device) {
  let waits = RESUMES.lock().is_ok_and(|resumes| {
    resumes
      .get(&device.id)
      .is_some_and(|resume| resume.loaded_at.is_none())
  });
  if !waits {
    return;
  }
  let target = console::ConsoleTarget {
    instance_id: device.instance_id.clone(),
    port: device.port,
    adb_path: None,
  };
  let reply = console::pool()
    .execute_with(&target, &console::Verb::SnapshotGet, CONSOLE_TIMEOUT)
    .await;
  if reply.is_ok_and(|reply| has_state(&reply.text())) {
    mark_loaded(&device.id);
  }
}

/// True when a `avd snapshot get` reply names the Quick Boot state. It is
/// `(null)` in a full boot, also in one that the emulator chose itself
/// because it could not load the state. Pure.
fn has_state(reply: &str) -> bool {
  reply.lines().any(|line| line.trim() == QUICKBOOT_SNAPSHOT)
}

fn mark_loaded(device_id: &str) {
  if let Ok(mut resumes) = RESUMES.lock()
    && let Some(resume) = resumes.get_mut(device_id)
  {
    resume.loaded_at.get_or_insert_with(Instant::now);
  }
}

/// True while [`start_cold`] stops and starts a device. Its record says
/// stopped for a moment, which is no reason to give the device up.
pub fn starts_again(device_id: &str) -> bool {
  STARTING_AGAIN
    .lock()
    .is_ok_and(|devices| devices.contains(device_id))
}

/// Someone stops the device, so [`start_cold`] must not start it again.
pub fn cancel(device_id: &str) {
  mark_again(device_id, false);
}

/// The app stops every device and quits.
pub fn cancel_all() {
  if let Ok(mut devices) = STARTING_AGAIN.lock() {
    devices.clear();
  }
}

fn mark_again(device_id: &str, again: bool) {
  if let Ok(mut devices) = STARTING_AGAIN.lock() {
    if again {
      devices.insert(device_id.to_string());
    } else {
      devices.remove(device_id);
    }
  }
}

/// Start a device again without the state that its guest does not wake up
/// from. Does nothing when the boot is over already, or when someone stops the
/// device.
pub async fn start_cold(app: AppHandle, device: Device) {
  let Some(fleet) = Fleet::of(&app) else {
    return;
  };
  let still_boots = fleet.devices.get(&device.id).is_some_and(|stored| {
    stored.status == DeviceStatus::Booting && stored.boot_started_at == device.boot_started_at
  });
  if !still_boots {
    return;
  }
  let Some(resume) = take(&device.id) else {
    return;
  };
  log::warn!(
    "{} did not answer after its saved state was loaded, so it starts without it",
    device.id
  );
  mark_again(&device.id, true);
  let started = async {
    stop::halt(&fleet, &device).await?;
    if !starts_again(&device.id) {
      return Ok(());
    }
    let request = launch::Launch {
      device: &device,
      role: launch::Role::Primary,
      headless: resume.headless,
    };
    launch::launch(&fleet, request).await.map(|_| ())
  }
  .await;
  if let Err(error) = started {
    log::warn!("{} did not start again: {error}", device.id);
    // A user who pressed Start in the meantime has a device that boots.
    let recorded = fleet.devices.mutate_if(
      &device.id,
      |stored| stored.status == DeviceStatus::Stopped,
      |stored| device::set_error(stored, error),
    );
    if let Err(error) = recorded {
      log::warn!("could not record why: {error}");
    }
    fleet.announce(&device.id);
  }
  mark_again(&device.id, false);
}

/// True when a stop of this device writes a Quick Boot state.
fn saves(device: &Device) -> bool {
  device.boot_policy == BootPolicy::QuickBoot && !device.read_only
}

/// Ask before a stop: true when the device saves a state and its guest does
/// not answer, so the state is of no use.
pub async fn saves_a_dead_guest(sdk_path: &Path, device: &Device) -> bool {
  if !saves(device) {
    return false;
  }
  match device.status {
    DeviceStatus::Running => !emulator::answers(sdk_path, device.port).await,
    DeviceStatus::Booting | DeviceStatus::NotResponding => true,
    // The stop that runs already has asked.
    DeviceStatus::Stopping | DeviceStatus::Stopped | DeviceStatus::Error => false,
  }
}

/// Remove the state that a stop has written.
pub fn drop_state(devices_dir: &Path, device: &Device) {
  let avd_dir = devices_dir.join(format!("{}.avd", device.avd_name));
  match store::delete_on_disk(&avd_dir, QUICKBOOT_SNAPSHOT) {
    Ok(()) => log::info!(
      "{} did not answer before it stopped, so its next start is a full boot",
      device.id
    ),
    Err(error) => log::warn!(
      "could not remove the state of {}: {}",
      device.id,
      error.message
    ),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const WHOLE: &str = "INFO         | Wait for emulator (pid 11096) 20 seconds to shutdown gracefully before kill\n\nINFO         | Saving with gfxstream=1\nINFO         | Saving snapshot 'default_boot' took 408 ms\nINFO         | removeAll\n";
  const CUT: &str = "INFO         | Wait for emulator (pid 11096) 20 seconds to shutdown gracefully before kill\n\nINFO         | Saving with gfxstream=1\n";

  fn quick() -> LaunchPlan {
    LaunchPlan::new(&BootPolicy::QuickBoot, false, false)
  }

  fn quick_device() -> Device {
    serde_json::from_value(serde_json::json!({
      "id": "a",
      "display_name": "A",
      "avd_name": "a",
      "preset_id": "google-pixel-8-2023",
      "api_level": 36,
      "abi": "x86_64",
      "tag": "google_apis",
      "status": "running",
      "port": 5554,
      "created_at": "2026-05-18T00:00:00Z",
      "instance_id": "instance-a",
      "error_message": null,
      "boot_started_at": null,
      "boot_policy": { "mode": "quickBoot" },
    }))
    .expect("device")
  }

  /// An AVD folder with a state, and the log of the last run.
  fn avd(log: Option<&str>) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().expect("tempdir");
    let avd = temp.path().join("a.avd");
    std::fs::create_dir_all(state_dir(&avd)).expect("state");
    std::fs::write(state_dir(&avd).join("ram.img"), b"ram").expect("ram");
    let file = temp.path().join("a.log");
    if let Some(log) = log {
      std::fs::write(&file, log).expect("log");
    }
    (temp, avd, file)
  }

  #[test]
  fn only_a_whole_save_starts_the_device() {
    let start = |log| {
      let (_temp, avd, file) = avd(log);
      Start::of(&quick(), &avd, &file)
    };
    assert_eq!(start(Some(WHOLE)), Start::Resumes);
    assert_eq!(start(Some(CUT)), Start::Cold);
    assert_eq!(start(Some("")), Start::Cold);
    assert_eq!(
      start(Some(
        "INFO         | Not saving state: emulator hasn't finished booting.\n"
      )),
      Start::Cold
    );
    // A save of a named snapshot says nothing about this one.
    assert_eq!(
      start(Some("INFO | Saving snapshot 'signed-in' took 408 ms\n")),
      Start::Cold
    );
    assert_eq!(start(None), Start::Resumes, "a clone has no log yet");
    assert_eq!(Start::Cold.flags(), ["-no-snapshot-load"]);
    assert!(Start::Resumes.flags().is_empty());
  }

  #[test]
  fn the_emulator_names_the_state_that_it_has() {
    assert!(has_state("default_boot"));
    assert!(has_state("default_boot\r\n"));
    assert!(!has_state("(null)"));
    assert!(!has_state("signed-in"));
    assert!(!has_state(""));
  }

  #[test]
  fn a_start_without_a_state_is_not_a_resume() {
    let (_temp, avd, file) = avd(Some(WHOLE));
    let cold = LaunchPlan::new(&BootPolicy::ColdBoot, false, false);
    assert_eq!(Start::of(&cold, &avd, &file), Start::Other);
    let wiped = LaunchPlan::new(&BootPolicy::QuickBoot, false, true);
    assert_eq!(Start::of(&wiped, &avd, &file), Start::Other);
    std::fs::remove_dir_all(state_dir(&avd)).expect("remove");
    assert_eq!(Start::of(&quick(), &avd, &file), Start::Other);
  }

  #[test]
  fn the_clock_starts_when_the_state_is_loaded() {
    let id = "resume-clock";
    mark_loaded(id);
    assert_eq!(loaded_for(id), None, "a cold boot has no clock");
    begin(id, true);
    assert_eq!(loaded_for(id), None, "it loads");
    mark_loaded(id);
    let first = loaded_for(id).expect("a clock");
    std::thread::sleep(Duration::from_millis(5));
    mark_loaded(id);
    assert!(
      loaded_for(id).expect("a clock") > first,
      "a second answer starts no new clock"
    );
    assert!(end(id));
    assert_eq!(loaded_for(id), None);
    assert!(!end(id), "a boot ends once");
  }

  #[test]
  fn only_a_device_that_writes_a_state_is_asked_before_its_stop() {
    let quick = quick_device();
    assert!(saves(&quick));
    assert!(!saves(&Device {
      read_only: true,
      ..quick.clone()
    }));
    assert!(!saves(&Device {
      boot_policy: BootPolicy::ColdBoot,
      ..quick
    }));
  }

  #[test]
  fn a_guest_that_does_not_answer_leaves_no_state() {
    for (status, dead) in [
      (DeviceStatus::Booting, true),
      (DeviceStatus::NotResponding, true),
      // There is no adb at this path, so nothing answers.
      (DeviceStatus::Running, true),
      // A second press on Stop must not remove what the first one saves.
      (DeviceStatus::Stopping, false),
    ] {
      let device = Device {
        status,
        ..quick_device()
      };
      let asked = tauri::async_runtime::block_on(saves_a_dead_guest(Path::new("/none"), &device));
      assert_eq!(asked, dead, "{status:?}");
    }
  }

  #[test]
  fn a_stop_ends_the_wait_for_the_next_start() {
    let id = "resume-again";
    mark_again(id, true);
    assert!(starts_again(id));
    cancel(id);
    assert!(!starts_again(id));
  }

  #[test]
  fn dropping_a_state_keeps_the_disks() {
    let (temp, avd, _file) = avd(None);
    std::fs::write(avd.join("userdata-qemu.img.qcow2"), b"data").expect("disk");
    drop_state(temp.path(), &quick_device());
    assert!(!state_dir(&avd).exists());
    assert!(avd.join("userdata-qemu.img.qcow2").exists());
  }
}
