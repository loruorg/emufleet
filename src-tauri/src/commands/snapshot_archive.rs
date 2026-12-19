//! Snapshot export and import.
//!
//! An export writes one snapshot and its device's disks to one file. An
//! import makes a new device from such a file and boots it from the snapshot
//! when the emulator says the snapshot loads. See [`crate::snapshot::portable`]
//! for why a snapshot cannot travel without its disks.
//!
//! Both report progress as [`EVENT_ARCHIVE_PROGRESS`] and stop on
//! [`cancel_snapshot_archive`]. A failed or cancelled transfer leaves no file
//! behind.

use super::snapshot::{Target, resolve, run_check_snapshot_loadable};
use crate::device::{self, Device, DeviceStatus, DeviceStore};
use crate::emulator::EmulatorStore;
use crate::fleet::clone;
use crate::runtime::proc;
use crate::snapshot::archive::{self, ExportContext, Progress};
use crate::snapshot::portable::{self, ArchiveManifest, Compatibility, Host};
use crate::snapshot::qcow2::{self, DiskTable};
use crate::snapshot::{
  BootPolicy, Loadable, Snapshot, SnapshotError, SnapshotErrorKind, policy, store,
};
use crate::{avd::ini::IniFile, sdk};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

/// Progress of an export or an import.
pub const EVENT_ARCHIVE_PROGRESS: &str = "snapshot-archive-progress";

/// How often a running transfer reports.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);

/// One progress report. `job` is what [`cancel_snapshot_archive`] takes.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveProgress {
  pub job: String,
  pub done_bytes: u64,
  pub total_bytes: u64,
}

/// The job key of an import. An export's key is its device id.
pub fn import_job(archive: &str) -> String {
  format!("import:{archive}")
}

fn cancelled_task() -> SnapshotError {
  SnapshotError::new(
    SnapshotErrorKind::Io,
    "The transfer stopped before it finished.",
  )
}

/// A progress callback that reports at most each [`PROGRESS_INTERVAL`].
fn reporter(app: AppHandle, job: String, total_bytes: u64) -> impl FnMut(u64) {
  let mut last: Option<Instant> = None;
  move |done_bytes| {
    if done_bytes < total_bytes && last.is_some_and(|at| at.elapsed() < PROGRESS_INTERVAL) {
      return;
    }
    last = Some(Instant::now());
    if let Err(error) = app.emit(
      EVENT_ARCHIVE_PROGRESS,
      ArchiveProgress {
        job: job.clone(),
        done_bytes,
        total_bytes,
      },
    ) {
      log::warn!("could not emit {EVENT_ARCHIVE_PROGRESS}: {error}");
    }
  }
}

/// `emulator -version`'s first line, or `None` when it cannot be run.
async fn emulator_version(sdk_path: &Path) -> Option<String> {
  let mut command = proc::hidden_command(sdk::get_emulator_path(sdk_path));
  command.arg("-version");
  let output = proc::run_async(command, Duration::from_secs(20))
    .await
    .ok()?;
  output.stdout.lines().next().map(str::to_string)
}

async fn host() -> Host {
  let sdk_root = sdk::detect_sdk();
  let emulator_version = match &sdk_root {
    Some(root) => emulator_version(root).await,
    None => None,
  };
  Host {
    sdk_root,
    emulator_version,
  }
}

// ---------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------

fn export_context(target: &Target, name: &str, emulator_version: Option<String>) -> ExportContext {
  let ini = target.config_ini();
  ExportContext {
    snapshot_name: name.to_string(),
    source_device: target.device.display_name.clone(),
    source_avd: target.device.avd_name.clone(),
    source_avd_dir: target.avd_dir.to_string_lossy().into_owned(),
    source_sdk_root: target
      .sdk_path
      .as_deref()
      .map(|path| path.to_string_lossy().into_owned())
      .unwrap_or_default(),
    preset_id: target.device.preset_id.clone(),
    api_level: target.device.api_level,
    abi: target.device.abi.clone(),
    tag: target.device.tag.clone(),
    system_image: ini
      .as_ref()
      .and_then(|ini| ini.get(portable::SYSTEM_IMAGE_KEY).map(str::to_string))
      .unwrap_or_default(),
    hardware: ini
      .as_ref()
      .map(portable::hardware_from_ini)
      .unwrap_or_default(),
    emulator_version,
  }
}

/// Write one snapshot and its device's disks to a file.
///
/// The device must be stopped: its disks are copied, and a running emulator
/// writes to them. A start is refused while the export runs.
#[tauri::command]
pub async fn export_snapshot(
  app: AppHandle,
  device_id: String,
  name: String,
  destination: String,
  devices: State<'_, DeviceStore>,
  emulator: State<'_, EmulatorStore>,
) -> Result<ArchiveManifest, SnapshotError> {
  policy::validate_snapshot_name(&name).map_err(SnapshotError::invalid)?;
  let destination = PathBuf::from(destination);
  if !destination.is_absolute() {
    return Err(SnapshotError::invalid(
      "Choose where to save the archive with the file dialog.",
    ));
  }
  let target = resolve(&device_id, &devices)?;
  if !store::snapshots_dir(&target.avd_dir).join(&name).is_dir() {
    return Err(SnapshotError::not_found(&name, &target.device.display_name));
  }
  target.require_stopped("export a snapshot")?;

  // The claim first, then a fresh look: a start takes its own claim and then
  // refuses while this one runs, so the disks are never read mid-write.
  let token = archive::begin(&device_id)?;
  let started = crate::lifecycle::launch::is_starting(&device_id)
    || devices
      .get(&device_id)
      .is_none_or(|device| device.status.is_active())
    || emulator.is_running_instance(&target.device.instance_id);
  if started {
    archive::end(&device_id);
    return Err(SnapshotError::new(
      SnapshotErrorKind::Running,
      format!(
        "{} is starting. Stop it before you export a snapshot.",
        target.device.display_name
      ),
    ));
  }

  let version = match &target.sdk_path {
    Some(sdk_path) => emulator_version(sdk_path).await,
    None => None,
  };
  let context = export_context(&target, &name, version);
  let avd_dir = target.avd_dir.clone();
  let job = device_id.clone();
  let outcome = tauri::async_runtime::spawn_blocking(move || {
    if let Some(qemu_img) = qcow2::qemu_img() {
      let table = DiskTable::read(&qemu_img, &avd_dir)?;
      if table.has_overlays() && !table.holds(&name) {
        return Err(SnapshotError::new(
          SnapshotErrorKind::Refused,
          format!("\"{name}\" cannot load: its disk part is missing. There is nothing to export."),
        ));
      }
    }
    let manifest = archive::plan_export(&avd_dir, &context)?;
    let folder = destination.parent().unwrap_or(&destination);
    archive::require_space(folder, manifest.total_bytes, "export this snapshot")?;
    let mut on_bytes = reporter(app, job, manifest.total_bytes);
    let is_cancelled = || token.is_cancelled();
    archive::write_archive(
      &avd_dir,
      &manifest,
      &destination,
      &mut Progress {
        on_bytes: &mut on_bytes,
        is_cancelled: &is_cancelled,
      },
    )?;
    Ok(manifest)
  })
  .await;
  archive::end(&device_id);
  outcome.map_err(|_| cancelled_task())?
}

/// Stop a running export (key: the device id) or import (key: from
/// [`import_job`]). `false` when nothing runs under that key.
#[tauri::command]
pub async fn cancel_snapshot_archive(job: String) -> Result<bool, SnapshotError> {
  Ok(archive::cancel(&job))
}

// ---------------------------------------------------------------------------
// Import
// ---------------------------------------------------------------------------

/// What an archive holds, and whether it can become a device here.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveInspection {
  pub manifest: ArchiveManifest,
  pub compatibility: Compatibility,
  /// The name the new device gets unless the user types one.
  pub suggested_name: String,
}

/// `base`, or `base (2)`, `(3)` … when a device already has that name. Pure.
pub fn unique_name(base: &str, existing: &[String]) -> String {
  if !existing.iter().any(|name| name == base) {
    return base.to_string();
  }
  (2..1000u32)
    .map(|suffix| format!("{base} ({suffix})"))
    .find(|candidate| !existing.iter().any(|name| name == candidate))
    .unwrap_or_else(|| base.to_string())
}

fn display_names(devices: &DeviceStore) -> Vec<String> {
  devices
    .list()
    .into_iter()
    .map(|device| device.display_name)
    .collect()
}

async fn read_manifest(archive: PathBuf) -> Result<ArchiveManifest, SnapshotError> {
  tauri::async_runtime::spawn_blocking(move || archive::read_manifest(&archive))
    .await
    .map_err(|_| cancelled_task())?
}

#[tauri::command]
pub async fn inspect_snapshot_archive(
  archive: String,
  devices: State<'_, DeviceStore>,
) -> Result<ArchiveInspection, SnapshotError> {
  let manifest = read_manifest(PathBuf::from(archive)).await?;
  let compatibility = portable::check_compatibility(&manifest, &host().await);
  Ok(ArchiveInspection {
    suggested_name: unique_name(&manifest.source_device, &display_names(&devices)),
    manifest,
    compatibility,
  })
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportArgs {
  pub archive: String,
  /// Blank uses [`ArchiveInspection::suggested_name`].
  #[serde(default)]
  pub display_name: Option<String>,
  /// The window choice the new device's starts use, so the emulator checks
  /// the snapshot with the same flags. Absent means headless.
  #[serde(default)]
  pub headless: Option<bool>,
}

/// What an import made.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
  /// The new device, already in the catalog.
  pub device: Device,
  pub snapshot: Snapshot,
  pub compatibility: Compatibility,
  /// The emulator's verdict on the snapshot. The device boots from it only
  /// when this is `Yes`; otherwise it cold-boots.
  pub verified: Option<Loadable>,
}

/// Where an import writes.
struct ImportPlan {
  staging: PathBuf,
  staging_name: String,
  avd_dir: PathBuf,
  pointer: PathBuf,
  avd_name: String,
  device_id: String,
}

impl ImportPlan {
  fn new(devices_dir: &Path) -> Self {
    let device_id = uuid::Uuid::new_v4().to_string();
    let avd_name = format!("emufleet_{device_id}");
    let staging_name = format!("{}{device_id}", store::STAGING_PREFIX);
    Self {
      staging: devices_dir.join(&staging_name),
      staging_name,
      avd_dir: devices_dir.join(format!("{avd_name}.avd")),
      pointer: devices_dir.join(format!("{avd_name}.ini")),
      avd_name,
      device_id,
    }
  }

  /// Remove everything this import wrote.
  fn undo(&self) {
    for dir in [&self.staging, &self.avd_dir] {
      if let Err(error) = std::fs::remove_dir_all(dir)
        && error.kind() != std::io::ErrorKind::NotFound
      {
        log::error!(
          "could not remove the failed import {}: {error}",
          dir.display()
        );
      }
    }
    let _ = std::fs::remove_file(&self.pointer);
  }
}

/// Make a new device from a snapshot archive.
#[tauri::command]
pub async fn import_snapshot(
  app: AppHandle,
  args: ImportArgs,
  devices: State<'_, DeviceStore>,
) -> Result<ImportReport, SnapshotError> {
  let job = import_job(&args.archive);
  let token = archive::begin(&job)?;
  let outcome = run_import(app, &args, &devices, &job, &token).await;
  archive::end(&job);
  outcome
}

async fn run_import(
  app: AppHandle,
  args: &ImportArgs,
  devices: &DeviceStore,
  job: &str,
  token: &crate::sdk::installer::CancellationToken,
) -> Result<ImportReport, SnapshotError> {
  let archive_path = PathBuf::from(&args.archive);
  let manifest = read_manifest(archive_path.clone()).await?;
  let host = host().await;
  let compatibility = portable::check_compatibility(&manifest, &host);
  if !compatibility.compatible {
    return Err(SnapshotError::new(
      SnapshotErrorKind::Incompatible,
      format!(
        "This archive cannot become a device here. {}",
        compatibility.refusal()
      ),
    ));
  }
  let sdk_root = host.sdk_root.clone().unwrap_or_default();
  let display_name = match args.display_name.as_deref().map(str::trim) {
    Some(typed) if !typed.is_empty() => {
      clone::validate_display_name(typed).map_err(|e| SnapshotError::invalid(e.message))?
    }
    _ => unique_name(&manifest.source_device, &display_names(devices)),
  };

  let plan = ImportPlan::new(&devices.devices_dir);
  let staging_token = archive::begin(&plan.staging_name)?;
  let unpacked = {
    let devices_dir = devices.devices_dir.clone();
    let manifest = manifest.clone();
    let staging = plan.staging.clone();
    let avd_dir = plan.avd_dir.clone();
    let token = token.clone();
    let job = job.to_string();
    tauri::async_runtime::spawn_blocking(move || {
      // A crash or a quit during an earlier import left this behind.
      store::sweep_staging(&devices_dir, &archive::running);
      archive::verify_entries(&archive_path, &manifest)?;
      archive::require_space(&devices_dir, manifest.total_bytes, "import this snapshot")?;
      let mut on_bytes = reporter(app, job, manifest.total_bytes);
      let is_cancelled = || token.is_cancelled();
      archive::extract(
        &archive_path,
        &manifest,
        &staging,
        &mut Progress {
          on_bytes: &mut on_bytes,
          is_cancelled: &is_cancelled,
        },
      )?;
      std::fs::rename(&staging, &avd_dir).map_err(|e| SnapshotError::io("install", &avd_dir, &e))
    })
    .await
    .map_err(|_| cancelled_task())
    .and_then(|result| result)
  };
  drop(staging_token);
  archive::end(&plan.staging_name);
  if let Err(error) = unpacked {
    plan.undo();
    return Err(error);
  }

  let finished = {
    let manifest = manifest.clone();
    let display_name = display_name.clone();
    let avd_dir = plan.avd_dir.clone();
    let pointer = plan.pointer.clone();
    let avd_name = plan.avd_name.clone();
    let sdk_root = sdk_root.clone();
    tauri::async_runtime::spawn_blocking(move || {
      finish_avd(
        &manifest,
        &avd_dir,
        &pointer,
        &avd_name,
        &display_name,
        &sdk_root,
      )
    })
    .await
    .map_err(|_| cancelled_task())
    .and_then(|result| result)
  };
  if let Err(error) = finished {
    plan.undo();
    return Err(error);
  }

  let mut record = Device {
    id: plan.device_id.clone(),
    display_name,
    avd_name: plan.avd_name.clone(),
    preset_id: manifest.preset_id.clone(),
    api_level: manifest.api_level,
    abi: manifest.abi.clone(),
    tag: manifest.tag.clone(),
    status: DeviceStatus::Stopped,
    created_at: chrono::Utc::now().to_rfc3339(),
    instance_id: device::new_instance_id(),
    ..Device::default()
  };
  if let Err(error) = devices.insert(record.clone()) {
    plan.undo();
    return Err(SnapshotError::new(
      SnapshotErrorKind::Io,
      format!("The device was unpacked but could not be added to the list: {error}"),
    ));
  }

  // The emulator is the judge. Only a snapshot it says loads becomes the boot
  // source; anything else leaves the device to cold-boot.
  let verified = match &host.sdk_root {
    Some(root) => Some(
      run_check_snapshot_loadable(
        root,
        &plan.avd_name,
        &manifest.snapshot_name,
        args.headless.unwrap_or(true),
      )
      .await,
    ),
    None => None,
  };
  if matches!(verified, Some(Loadable::Yes)) {
    let chosen = BootPolicy::NamedSnapshot {
      name: manifest.snapshot_name.clone(),
    };
    let _ = devices.mutate(&record.id, |device| device.boot_policy = chosen.clone());
    let config = plan.avd_dir.join("config.ini");
    if let Ok(mut ini) = IniFile::load(&config)
      && policy::apply_policy_to_ini(&mut ini, &chosen).is_ok()
      && let Err(error) = ini.save(&config)
    {
      log::warn!(
        "could not mirror the boot policy into {}: {error}",
        config.display()
      );
    }
    record.boot_policy = chosen;
  }

  let snapshot_dir = store::snapshots_dir(&plan.avd_dir).join(&manifest.snapshot_name);
  Ok(ImportReport {
    device: record,
    snapshot: store::read_one(&snapshot_dir, &manifest.snapshot_name),
    compatibility,
    verified,
  })
}

/// Turn an unpacked archive into this machine's AVD: its own name, a pointer
/// file, no stale locks, paths that name this machine, and disks set to the
/// snapshot with no other snapshot in them.
fn finish_avd(
  manifest: &ArchiveManifest,
  avd_dir: &Path,
  pointer: &Path,
  avd_name: &str,
  display_name: &str,
  sdk_root: &Path,
) -> Result<(), SnapshotError> {
  let fleet =
    |error: crate::fleet::FleetError| SnapshotError::new(SnapshotErrorKind::Io, error.message);
  clone::rewrite_config(avd_dir, avd_name, display_name).map_err(fleet)?;
  let body = clone::fallback_pointer_body(
    &avd_dir.to_string_lossy(),
    avd_name,
    &format!("android-{}", manifest.api_level),
  );
  std::fs::write(pointer, body).map_err(|e| SnapshotError::io("write", pointer, &e))?;
  clone::purge_locks(avd_dir);

  let hardware = store::snapshots_dir(avd_dir)
    .join(&manifest.snapshot_name)
    .join("hardware.ini");
  if let Ok(body) = std::fs::read_to_string(&hardware) {
    let moves = vec![
      (
        manifest.source_avd_dir.clone(),
        avd_dir.to_string_lossy().into_owned(),
      ),
      (
        manifest.source_sdk_root.clone(),
        sdk_root.to_string_lossy().into_owned(),
      ),
    ];
    let rewritten = portable::rewrite_hardware_ini(&body, &moves, avd_name);
    std::fs::write(&hardware, rewritten).map_err(|e| SnapshotError::io("write", &hardware, &e))?;
  }

  if let Some(qemu_img) = qcow2::qemu_img() {
    let table = DiskTable::read(&qemu_img, avd_dir)?;
    for name in table.names().keys() {
      if name != &manifest.snapshot_name {
        table.delete(&qemu_img, name)?;
      }
    }
    // A cold boot then starts from the snapshot's disk state, not from the
    // source device's state at export time.
    table.revert(&qemu_img, &manifest.snapshot_name)?;
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::{export_context, import_job, unique_name};
  use crate::commands::snapshot::Target;
  use crate::device::{Device, DeviceStatus};
  use std::path::PathBuf;

  fn device() -> Device {
    Device {
      id: "dev-1".to_string(),
      display_name: "Pixel 9a".to_string(),
      avd_name: "emufleet_a".to_string(),
      preset_id: "pixel-9a".to_string(),
      api_level: 36,
      abi: "arm64-v8a".to_string(),
      tag: "google_apis_playstore".to_string(),
      status: DeviceStatus::Stopped,
      ..Device::default()
    }
  }

  #[test]
  fn an_export_context_records_the_system_image_and_the_paths_to_move() {
    let temp = tempfile::tempdir().expect("tempdir");
    let avd = temp.path().join("emufleet_a.avd");
    std::fs::create_dir_all(&avd).expect("mkdir");
    std::fs::write(
      avd.join("config.ini"),
      "hw.ramSize=4096\nimage.sysdir.1=system-images/android-36/google_apis_playstore/arm64-v8a/\n",
    )
    .expect("config");
    let target = Target {
      device: device(),
      avd_dir: avd.clone(),
      sdk_path: Some(PathBuf::from("/sdk")),
    };
    let context = export_context(&target, "signed-in", Some("36.2.12.0".to_string()));
    assert_eq!(context.snapshot_name, "signed-in");
    assert_eq!(context.preset_id, "pixel-9a");
    assert_eq!(
      context.system_image,
      "system-images/android-36/google_apis_playstore/arm64-v8a/"
    );
    assert_eq!(context.source_sdk_root, "/sdk");
    assert_eq!(context.source_avd_dir, avd.to_string_lossy());
    assert_eq!(
      context.hardware.get("hw.ramSize").map(String::as_str),
      Some("4096")
    );
  }

  #[test]
  fn an_imported_device_gets_a_free_name() {
    let existing = vec!["Pixel 9a".to_string(), "Pixel 9a (2)".to_string()];
    assert_eq!(unique_name("Pixel 9a", &existing), "Pixel 9a (3)");
    assert_eq!(unique_name("Tablet", &existing), "Tablet");
  }

  #[test]
  fn an_import_job_never_collides_with_a_device_id() {
    assert_eq!(import_job("/a/b.emufleetsnap"), "import:/a/b.emufleetsnap");
  }
}
