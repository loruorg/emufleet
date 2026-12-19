//! Snapshot and boot-policy commands.
//!
//! The work is in [`crate::snapshot`], which knows nothing about Tauri. This
//! module resolves a device id to an AVD directory and a console target,
//! decides which of the two sources a request should go to, and keeps the
//! device record in step.
//!
//! Every command is an `async fn`. A plain `pub fn` marked `#[tauri::command]`
//! runs inline on the IPC thread, and several of these wait on a socket or on
//! a whole emulator process — `-check-snapshot-loadable` can take the better
//! part of a minute — so a synchronous one would freeze the window outright.
//!
//! # Which source answers which request
//!
//! | Request | Device running | Device stopped |
//! |---|---|---|
//! | list | disk, enriched by the console | disk |
//! | save / load | console | refused, it needs a live VM |
//! | delete | console, then disk | disk |
//! | boot policy | record, mirrored to `config.ini` | same |
//!
//! Export and import are in `snapshot_archive.rs`.
//!
//! Listing is deliberately disk-first. A user opens the snapshot list to
//! choose what the *next* start boots from, which means the device is usually
//! off, and a console-only implementation would show them an empty list at
//! exactly the moment they need it.

use crate::console::{ConsoleTarget, Verb, pool};
use crate::device::{Device, DeviceStore};
use crate::snapshot::policy::{self, WipePlan, validate_snapshot_name};
use crate::snapshot::qcow2::{self, DiskTable};
use crate::snapshot::store;
use crate::snapshot::{
  BootPolicy, LaunchPlan, Loadable, Snapshot, SnapshotAvailability, SnapshotError,
  SnapshotErrorKind,
};
use crate::{avd::ini::IniFile, paths, runtime::proc, sdk};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tauri::State;

/// How long `emulator -check-snapshot-loadable` is given.
///
/// It starts a real emulator far enough to open the snapshot, which took tens
/// of seconds on this machine, so this is generous on purpose. It is still a
/// deadline: without one a wedged emulator would hold the blocking pool
/// forever.
const CHECK_TIMEOUT: Duration = Duration::from_secs(240);

/// Everything the pure layer needs about one device.
#[derive(Debug)]
pub(crate) struct Target {
  pub(crate) device: Device,
  pub(crate) avd_dir: PathBuf,
  pub(crate) sdk_path: Option<PathBuf>,
}

impl Target {
  fn snapshot_dir(&self, name: &str) -> PathBuf {
    store::snapshots_dir(&self.avd_dir).join(name)
  }

  /// Refuse every snapshot operation on a read-only fan-out clone.
  ///
  /// The emulator would refuse it too — `KO: ... is disabled because
  /// "-read-only" was specified` — but only after a round trip, and with its
  /// own wording. Refusing here means the UI can grey the control out instead
  /// of showing a failure the user cannot do anything about.
  pub(crate) fn require_writable(&self) -> Result<(), SnapshotError> {
    if self.device.read_only {
      return Err(SnapshotError::new(
        SnapshotErrorKind::ReadOnly,
        format!(
          "{} is running as a read-only clone, and the emulator disables all \
           snapshot commands under -read-only. Start it on its own to use \
           snapshots.",
          self.device.display_name
        ),
      ));
    }
    Ok(())
  }

  fn require_running(&self, action: &str) -> Result<ConsoleTarget, SnapshotError> {
    if !self.device.status.is_active() || self.device.port == 0 {
      return Err(SnapshotError::new(
        SnapshotErrorKind::NotRunning,
        format!("{} must be running to {action}.", self.device.display_name),
      ));
    }
    Ok(ConsoleTarget {
      instance_id: self.device.instance_id.clone(),
      port: self.device.port,
      adb_path: self.sdk_path.as_deref().map(sdk::get_adb_path),
    })
  }

  pub(crate) fn require_stopped(&self, action: &str) -> Result<(), SnapshotError> {
    if self.device.status.is_active() {
      return Err(SnapshotError::new(
        SnapshotErrorKind::Running,
        format!(
          "{} is {}. Stop it before you {action}.",
          self.device.display_name,
          if matches!(self.device.status, crate::device::DeviceStatus::Booting) {
            "still booting"
          } else {
            "running"
          }
        ),
      ));
    }
    Ok(())
  }

  pub(crate) fn config_ini(&self) -> Option<IniFile> {
    IniFile::load(&self.avd_dir.join("config.ini")).ok()
  }

  /// The disk parts of this AVD's snapshots, when `qemu-img` can read them.
  fn disk_table(&self) -> Option<(PathBuf, DiskTable)> {
    let qemu_img = qcow2::qemu_img()?;
    match DiskTable::read(&qemu_img, &self.avd_dir) {
      Ok(table) => Some((qemu_img, table)),
      Err(error) => {
        log::debug!(
          "could not read the disk snapshots of {}: {error}",
          self.device.display_name
        );
        None
      }
    }
  }
}

pub(crate) fn resolve(id: &str, devices: &DeviceStore) -> Result<Target, SnapshotError> {
  let device = devices.get(id).ok_or_else(|| {
    SnapshotError::new(
      SnapshotErrorKind::NotFound,
      "That device is not in the catalog.".to_string(),
    )
  })?;
  Ok(Target {
    // Through the AVD's own pointer file, never by gluing ".avd" onto the
    // name: on this machine `Pixel_9a.ini` points at `Pixel_9a_2.avd`, and
    // guessing would read another AVD's snapshots with no error anywhere.
    avd_dir: store::resolve_avd_dir(&paths::devices_dir(), &device.avd_name),
    sdk_path: sdk::detect_sdk(),
    device,
  })
}

/// Ask a running device's console for its snapshot table.
///
/// A console failure is not an error here: the disk already answered, and a
/// device whose console is briefly unreachable should still list its
/// snapshots.
async fn console_rows(target: &Target) -> Vec<store::ConsoleRow> {
  let Ok(console) = target.require_running("list snapshots") else {
    return Vec::new();
  };
  if target.device.read_only {
    // The emulator refuses `avd snapshot list` under -read-only, and asking
    // only produces a KO in the log.
    return Vec::new();
  }
  match pool().execute(&console, &Verb::SnapshotList).await {
    Ok(reply) => store::parse_console_list(&reply.text()),
    Err(error) => {
      log::debug!(
        "console snapshot list for {} failed, using disk only: {error}",
        target.device.display_name
      );
      Vec::new()
    }
  }
}

// ---------------------------------------------------------------------------
// Listing
// ---------------------------------------------------------------------------

/// Every snapshot this device has, from disk and from the console.
#[tauri::command]
pub async fn list_snapshots(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<Vec<Snapshot>, SnapshotError> {
  let target = resolve(&device_id, &devices)?;
  // Older versions unpacked imports here, and a crash left them behind.
  store::sweep_staging(&store::snapshots_dir(&target.avd_dir), &|_| false);
  let on_disk = store::list_on_disk(&target.avd_dir)?;
  let rows = console_rows(&target).await;
  let mut merged = store::merge(on_disk, &rows);
  let avd = Target {
    device: target.device.clone(),
    avd_dir: target.avd_dir.clone(),
    sdk_path: None,
  };
  if let Some((_, table)) = tauri::async_runtime::spawn_blocking(move || avd.disk_table())
    .await
    .ok()
    .flatten()
  {
    store::apply_disk_table(&mut merged, &table);
  }
  Ok(merged)
}

/// Whether this device may use snapshots at all.
#[tauri::command]
pub async fn snapshot_availability(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<SnapshotAvailability, SnapshotError> {
  let target = resolve(&device_id, &devices)?;
  Ok(SnapshotAvailability::for_device(target.device.read_only))
}

// ---------------------------------------------------------------------------
// Live snapshot verbs
// ---------------------------------------------------------------------------

/// Take a snapshot of a running device.
#[tauri::command]
pub async fn save_snapshot(
  device_id: String,
  name: String,
  devices: State<'_, DeviceStore>,
) -> Result<Snapshot, SnapshotError> {
  validate_snapshot_name(&name).map_err(SnapshotError::invalid)?;
  let target = resolve(&device_id, &devices)?;
  target.require_writable()?;
  let console = target.require_running("take a snapshot")?;
  pool()
    .execute_with(
      &console,
      &Verb::SnapshotSave { name: name.clone() },
      crate::snapshot::VERB_TIMEOUT,
    )
    .await?;
  // Report the snapshot as it actually landed on disk, so the caller gets its
  // real size and creation time rather than an optimistic placeholder.
  //
  // Unless it has not landed: the console answered `OK`, so the save happened,
  // and reading a directory that is not there yet would hand the UI a snapshot
  // with `has_ram: Some(false)` — "cannot be restored" — for a save that just
  // succeeded. Report what is actually known instead.
  let dir = target.snapshot_dir(&name);
  Ok(if dir.is_dir() {
    store::read_one(&dir, &name)
  } else {
    store::from_console_only(&name)
  })
}

/// Restore a running device to a snapshot, without restarting it.
#[tauri::command]
pub async fn load_snapshot(
  device_id: String,
  name: String,
  devices: State<'_, DeviceStore>,
) -> Result<(), SnapshotError> {
  validate_snapshot_name(&name).map_err(SnapshotError::invalid)?;
  let target = resolve(&device_id, &devices)?;
  target.require_writable()?;
  let console = target.require_running("restore a snapshot")?;
  if !target.snapshot_dir(&name).is_dir() {
    return Err(SnapshotError::not_found(&name, &target.device.display_name));
  }
  pool()
    .execute_with(
      &console,
      &Verb::SnapshotLoad { name },
      crate::snapshot::VERB_TIMEOUT,
    )
    .await?;
  // The loaded state has the guest settings of the moment it was saved, so
  // the route guards go on again.
  crate::egress::device_ready(target.device.clone());
  Ok(())
}

/// Delete a snapshot, through whichever route is available.
///
/// A running emulator holds the snapshot open, so it is asked to delete it and
/// the directory is then swept: the console reports success while sometimes
/// leaving the directory behind, and a stale directory would keep showing in
/// the list. When the device is stopped there is no console, and the directory
/// is the whole of it.
#[tauri::command]
pub async fn delete_snapshot(
  device_id: String,
  name: String,
  devices: State<'_, DeviceStore>,
) -> Result<(), SnapshotError> {
  validate_snapshot_name(&name).map_err(SnapshotError::invalid)?;
  let target = resolve(&device_id, &devices)?;
  if target.device.status.is_active() {
    target.require_writable()?;
    let console = target.require_running("delete a snapshot")?;
    // The emulator removes the disk part from every overlay itself.
    pool()
      .execute_with(
        &console,
        &Verb::SnapshotDelete { name: name.clone() },
        crate::snapshot::VERB_TIMEOUT,
      )
      .await?;
  } else {
    // With no emulator, the disk part in the overlays is removed here, or it
    // stays there unseen and blocks a disk resize.
    let avd_dir = target.avd_dir.clone();
    let device = target.device.clone();
    let disk_name = name.clone();
    let had_dir = target.snapshot_dir(&name).is_dir();
    let removed = tauri::async_runtime::spawn_blocking(move || {
      let probe = Target {
        device,
        avd_dir,
        sdk_path: None,
      };
      match probe.disk_table() {
        Some((qemu_img, table)) => table.delete(&qemu_img, &disk_name),
        None => Ok(0),
      }
    })
    .await
    .map_err(|_| {
      SnapshotError::new(
        SnapshotErrorKind::Io,
        "The delete was cancelled before it finished.",
      )
    })??;
    if !had_dir && removed == 0 {
      return Err(SnapshotError::not_found(&name, &target.device.display_name));
    }
  }
  store::delete_on_disk(&target.avd_dir, &name)?;

  // A boot policy pointing at a snapshot that no longer exists would make the
  // next start fail outright, because a named policy launches with
  // -force-snapshot-load.
  if target.device.boot_policy.snapshot_name() == Some(name.as_str()) {
    let _ = devices.mutate(&device_id, |device| {
      device.boot_policy = BootPolicy::ColdBoot;
    });
  }
  Ok(())
}

/// Which snapshot the running session was restored from, if any.
///
/// The console answers `(null)` when the device cold-booted, which becomes
/// `None` rather than the literal string.
#[tauri::command]
pub async fn current_snapshot(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<Option<String>, SnapshotError> {
  let target = resolve(&device_id, &devices)?;
  target.require_writable()?;
  let console = target.require_running("report its snapshot")?;
  let reply = pool().execute(&console, &Verb::SnapshotGet).await?;
  let text = reply.text().trim().to_string();
  Ok(if text.is_empty() || text == "(null)" {
    None
  } else {
    Some(text)
  })
}

/// Turn the Quick Boot auto-save on or off for the running session.
///
/// `avd snapshot remap 0` stops the emulator writing the session back over
/// `default_boot` when it exits, which is what makes a Quick Boot device
/// reproducible for a single run without changing its policy.
#[tauri::command]
pub async fn set_quickboot_autosave(
  device_id: String,
  enabled: bool,
  devices: State<'_, DeviceStore>,
) -> Result<(), SnapshotError> {
  let target = resolve(&device_id, &devices)?;
  target.require_writable()?;
  let console = target.require_running("change its Quick Boot setting")?;
  pool()
    .execute(&console, &Verb::SnapshotRemap { auto_save: enabled })
    .await?;
  Ok(())
}

// ---------------------------------------------------------------------------
// Boot policy
// ---------------------------------------------------------------------------

/// A device's boot policy and everything the UI needs to explain it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootPolicyView {
  pub policy: BootPolicy,
  pub availability: SnapshotAvailability,
  /// What the next start will actually do, including any downgrade.
  pub plan: LaunchPlan,
  /// `fastboot.forceColdBoot` as it currently stands in `config.ini`, so a
  /// disagreement introduced by another tool is visible rather than silent.
  pub config_ini_cold_boot: Option<bool>,
  pub pending_wipe: bool,
}

fn view(device: &Device, ini: Option<&IniFile>) -> BootPolicyView {
  BootPolicyView {
    plan: LaunchPlan::new(&device.boot_policy, device.read_only, device.pending_wipe),
    policy: device.boot_policy.clone(),
    availability: SnapshotAvailability::for_device(device.read_only),
    config_ini_cold_boot: ini.and_then(policy::read_force_cold_boot),
    pending_wipe: device.pending_wipe,
  }
}

#[tauri::command]
pub async fn get_boot_policy(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<BootPolicyView, SnapshotError> {
  let target = resolve(&device_id, &devices)?;
  Ok(view(&target.device, target.config_ini().as_ref()))
}

/// Choose how a device boots.
///
/// The record is the authority and is always written. `config.ini`'s
/// `fastboot.forceColdBoot` is mirrored alongside it so the same AVD launched
/// from Android Studio agrees, but only when the AVD is not open — the file is
/// shared, and a running emulator has already read it.
#[tauri::command]
pub async fn set_boot_policy(
  device_id: String,
  policy: BootPolicy,
  devices: State<'_, DeviceStore>,
) -> Result<BootPolicyView, SnapshotError> {
  let target = resolve(&device_id, &devices)?;
  if let Some(name) = policy.snapshot_name() {
    validate_snapshot_name(name).map_err(SnapshotError::invalid)?;
    let dir = target.snapshot_dir(name);
    if !dir.is_dir() {
      return Err(SnapshotError::not_found(name, &target.device.display_name));
    }
    // A named policy starts with -force-snapshot-load, so a snapshot that
    // cannot load makes every start fail.
    let mut chosen = vec![store::read_one(&dir, name)];
    let probe = Target {
      device: target.device.clone(),
      avd_dir: target.avd_dir.clone(),
      sdk_path: None,
    };
    if let Some((_, table)) = tauri::async_runtime::spawn_blocking(move || probe.disk_table())
      .await
      .ok()
      .flatten()
    {
      store::apply_disk_table(&mut chosen, &table);
    }
    if !chosen[0].loadable() {
      return Err(SnapshotError::new(
        SnapshotErrorKind::Refused,
        format!(
          "\"{name}\" cannot load: part of it is missing. {} would fail to start from it.",
          target.device.display_name
        ),
      ));
    }
  }
  if !matches!(policy, BootPolicy::ColdBoot) {
    target.require_writable()?;
  }

  devices
    .mutate(&device_id, |device| {
      device.boot_policy = policy.clone();
    })
    .map_err(|e| {
      SnapshotError::new(
        SnapshotErrorKind::Io,
        format!(
          "Could not save the boot policy for {}: {e}",
          target.device.display_name
        ),
      )
    })?;

  // Best effort, and deliberately not fatal: the record already holds the
  // decision, and failing the command because a shared file was busy would
  // leave the user unable to change a setting that did in fact change.
  let mut ini_after = None;
  if !target.device.status.is_active()
    && let Some(mut ini) = target.config_ini()
    && policy::apply_policy_to_ini(&mut ini, &policy).is_ok()
  {
    let path = target.avd_dir.join("config.ini");
    match ini.save(&path) {
      Ok(()) => ini_after = Some(ini),
      Err(e) => log::warn!(
        "could not mirror the boot policy into {}: {e}",
        path.display()
      ),
    }
  }

  let mut device = target.device.clone();
  device.boot_policy = policy;
  Ok(view(
    &device,
    ini_after.as_ref().or(target.config_ini().as_ref()),
  ))
}

// ---------------------------------------------------------------------------
// -check-snapshot-loadable
// ---------------------------------------------------------------------------

/// Ask the emulator whether a snapshot can actually be restored.
///
/// The verdict is read from the emulator's own words, never from its exit
/// status — see [`policy::parse_check_loadable`] for the captured output that
/// makes the status unusable. A device that is already running gets
/// [`Loadable::Unknown`] with the emulator's explanation, which is the honest
/// answer: the check refuses to run at all in that case, and calling a healthy
/// snapshot broken because the device happened to be on would be worse than
/// saying nothing.
///
/// `headless` is the window choice the next start uses. The check passes the
/// same `-gpu` and `-no-window` flags as that start, because the emulator
/// refuses a snapshot taken under another renderer ("different renderer
/// configured") or other window flags ("different emulator features").
/// Absent means headless, the default start.
#[tauri::command]
pub async fn check_snapshot_loadable(
  device_id: String,
  name: String,
  headless: Option<bool>,
  devices: State<'_, DeviceStore>,
) -> Result<Loadable, SnapshotError> {
  validate_snapshot_name(&name).map_err(SnapshotError::invalid)?;
  let target = resolve(&device_id, &devices)?;
  let sdk_path = target.sdk_path.clone().ok_or_else(|| {
    SnapshotError::new(
      SnapshotErrorKind::Unsupported,
      "No Android SDK detected, so the emulator cannot check the snapshot.".to_string(),
    )
  })?;
  Ok(
    run_check_snapshot_loadable(
      &sdk_path,
      &target.device.avd_name,
      &name,
      headless.unwrap_or(true),
    )
    .await,
  )
}

/// The flags a check needs to see the snapshot the way a start will: the
/// start's renderer and window flags. Verified on a real AVD: without them a
/// snapshot that loads answers "different renderer configured".
fn check_flags(headless: bool) -> Vec<String> {
  let mut flags = Vec::new();
  if headless {
    flags.push("-no-window".to_string());
  }
  flags.extend(crate::hostcheck::launch_flags(headless));
  flags
}

/// Spawn `emulator -avd <name> -check-snapshot-loadable <name>`.
///
/// The environment is `emulator.rs`'s own launch environment, because both
/// come from `proc::hidden_command`. Without `ANDROID_AVD_HOME` the emulator
/// searches `$HOME/.android/avd` and answers `Unknown AVD name`, which has
/// nothing to do with the snapshot.
///
/// Output is a few kilobytes of startup logging, well inside the pipe buffer
/// that `proc::run_capturing` drains after the wait.
pub(crate) async fn run_check_snapshot_loadable(
  sdk_path: &Path,
  avd_name: &str,
  snapshot: &str,
  headless: bool,
) -> Loadable {
  let mut command = proc::hidden_command(sdk::get_emulator_path(sdk_path));
  command.arg("-avd").arg(avd_name);
  command.args(check_flags(headless));
  command.arg("-check-snapshot-loadable").arg(snapshot);

  let outcome =
    tauri::async_runtime::spawn_blocking(move || proc::run_capturing(command, CHECK_TIMEOUT)).await;
  match outcome {
    Ok(Ok(output)) => {
      // The verdict is printed on stdout and the diagnostics on stderr; both
      // matter, because the blocking case is only ever on stderr.
      let text = format!("{}\n{}", output.stdout, output.stderr);
      policy::parse_check_loadable(output.code, &text)
    }
    Ok(Err(error)) => Loadable::Unknown {
      reason: format!("The emulator could not be run to check the snapshot: {error}"),
    },
    Err(_) => Loadable::Unknown {
      reason: "The snapshot check was cancelled before it finished.".to_string(),
    },
  }
}

// ---------------------------------------------------------------------------
// Factory reset
// ---------------------------------------------------------------------------

/// What a factory reset did.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WipeReport {
  pub plan: WipePlan,
  /// Set once the reset is armed. The next start passes `-wipe-data`.
  pub pending: bool,
  pub device_name: String,
}

/// Factory-reset a device: erase `/data` on its next start.
///
/// EmuFleet had no factory reset at all before this, which is a gap against
/// every competitor.
///
/// The reset is *armed* rather than performed, because `-wipe-data` is a launch
/// flag; the next start carries it and then clears the flag. What happens
/// immediately is the part that cannot wait: the Quick Boot snapshot is
/// deleted. Leaving it would let the next Quick Boot restore a RAM image
/// captured before the reset, and the user would watch their factory reset
/// undo itself. Named checkpoints are the user's own data and are kept unless
/// asked for, but they too predate the reset, so the report names them.
#[tauri::command]
pub async fn wipe_device(
  device_id: String,
  delete_named_snapshots: bool,
  devices: State<'_, DeviceStore>,
) -> Result<WipeReport, SnapshotError> {
  let target = resolve(&device_id, &devices)?;
  target.require_stopped("factory-reset it")?;

  let existing: Vec<String> = store::list_on_disk(&target.avd_dir)?
    .into_iter()
    .map(|s| s.name)
    .collect();
  let plan = policy::plan_wipe(&existing, delete_named_snapshots);
  for name in &plan.delete {
    store::delete_on_disk(&target.avd_dir, name)?;
  }

  devices
    .mutate(&device_id, |device| {
      device.pending_wipe = true;
      device.boot_policy = plan.reset_policy_to.clone();
    })
    .map_err(|e| {
      SnapshotError::new(
        SnapshotErrorKind::Io,
        format!(
          "The snapshots were removed but the reset could not be recorded for {}: {e}",
          target.device.display_name
        ),
      )
    })?;

  if let Some(mut ini) = target.config_ini()
    && policy::apply_policy_to_ini(&mut ini, &plan.reset_policy_to).is_ok()
  {
    let path = target.avd_dir.join("config.ini");
    if let Err(e) = ini.save(&path) {
      log::warn!(
        "could not mirror the cold-boot policy into {}: {e}",
        path.display()
      );
    }
  }

  Ok(WipeReport {
    plan,
    pending: true,
    device_name: target.device.display_name.clone(),
  })
}

#[cfg(test)]
mod tests {
  use super::{Target, view};
  use crate::device::{Device, DeviceStatus, DeviceStore};
  use crate::snapshot::SnapshotErrorKind;
  use crate::snapshot::policy::BootPolicy;
  use std::path::PathBuf;

  fn device() -> Device {
    Device {
      id: "dev-1".to_string(),
      display_name: "Pixel 9a".to_string(),
      avd_name: "Pixel_9a".to_string(),
      instance_id: "Pixel_9a#1".to_string(),
      api_level: 36,
      abi: "arm64-v8a".to_string(),
      tag: "google_apis_playstore".to_string(),
      status: DeviceStatus::Stopped,
      ..Device::default()
    }
  }

  fn target_for(device: Device, avd_dir: PathBuf) -> Target {
    Target {
      device,
      avd_dir,
      sdk_path: None,
    }
  }

  fn temp_avd() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().expect("tempdir");
    let avd = temp.path().join("Pixel_9a.avd");
    std::fs::create_dir_all(&avd).expect("mkdir");
    std::fs::write(
      avd.join("config.ini"),
      "hw.ramSize=4096\nhw.cpu.ncore=8\nfastboot.forceColdBoot=no\n",
    )
    .expect("config");
    (temp, avd)
  }

  #[test]
  fn a_read_only_clone_is_refused_before_any_console_round_trip() {
    let (_temp, avd) = temp_avd();
    let mut d = device();
    d.read_only = true;
    let target = target_for(d, avd);
    let error = target.require_writable().expect_err("must refuse");
    assert_eq!(error.kind, SnapshotErrorKind::ReadOnly);
    assert!(error.message.contains("-read-only"), "{}", error.message);
    assert!(error.message.contains("Pixel 9a"), "{}", error.message);
  }

  #[test]
  fn a_writable_device_is_not_refused() {
    let (_temp, avd) = temp_avd();
    assert!(target_for(device(), avd).require_writable().is_ok());
  }

  #[test]
  fn a_stopped_device_cannot_be_asked_to_take_a_snapshot() {
    let (_temp, avd) = temp_avd();
    let error = target_for(device(), avd)
      .require_running("take a snapshot")
      .expect_err("must refuse");
    assert_eq!(error.kind, SnapshotErrorKind::NotRunning);
    assert!(
      error.message.contains("Pixel 9a") && error.message.contains("take a snapshot"),
      "{}",
      error.message
    );
  }

  #[test]
  fn a_running_device_resolves_to_its_console_port() {
    let (_temp, avd) = temp_avd();
    let mut d = device();
    d.status = DeviceStatus::Running;
    d.port = 5554;
    let console = target_for(d, avd)
      .require_running("x")
      .expect("should resolve");
    assert_eq!(console.port, 5554);
    assert_eq!(console.serial(), "emulator-5554");
  }

  #[test]
  fn a_running_device_cannot_be_factory_reset_and_the_message_says_which_state() {
    let (_temp, avd) = temp_avd();
    let mut d = device();
    d.status = DeviceStatus::Booting;
    let error = target_for(d, avd.clone())
      .require_stopped("factory-reset it")
      .expect_err("must refuse");
    assert_eq!(error.kind, SnapshotErrorKind::Running);
    assert!(error.message.contains("still booting"), "{}", error.message);

    let mut d = device();
    d.status = DeviceStatus::Running;
    let error = target_for(d, avd)
      .require_stopped("factory-reset it")
      .expect_err("must refuse");
    assert!(error.message.contains("running"), "{}", error.message);
  }

  #[test]
  fn the_boot_policy_view_shows_the_plan_and_the_config_ini_mirror() {
    let (_temp, avd) = temp_avd();
    let mut d = device();
    d.boot_policy = BootPolicy::QuickBoot;
    let target = target_for(d, avd);
    let shown = view(&target.device, target.config_ini().as_ref());
    assert_eq!(shown.policy, BootPolicy::QuickBoot);
    assert!(shown.availability.available);
    assert!(shown.plan.args().is_empty(), "Quick Boot adds no flags");
    assert_eq!(shown.config_ini_cold_boot, Some(false));
    assert!(!shown.pending_wipe);
  }

  #[test]
  fn the_view_of_a_read_only_clone_shows_the_downgrade_the_launch_will_apply() {
    let (_temp, avd) = temp_avd();
    let mut d = device();
    d.read_only = true;
    d.boot_policy = BootPolicy::QuickBoot;
    let target = target_for(d, avd);
    let shown = view(&target.device, None);
    assert!(!shown.availability.available);
    assert_eq!(shown.plan.effective, BootPolicy::ColdBoot);
    assert!(shown.plan.args().contains(&"-read-only".to_string()));
  }

  #[test]
  fn an_unknown_device_is_refused_by_name() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    let error = super::resolve("nope", &store).expect_err("unknown");
    assert_eq!(error.kind, SnapshotErrorKind::NotFound);
  }
}
