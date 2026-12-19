//! The apps command surface: install, package management, file transfer.
//!
//! All of the real work lives in [`crate::apps`] and [`crate::adb`], which know
//! nothing about Tauri or the device store. This module is the glue: turn a
//! device id into a serial that has been **proved** to still be that device,
//! call the service layer, and hand back something serialisable.
//!
//! # Every command is `async`
//!
//! A `#[tauri::command] pub fn` compiles to `ExecutionContext::Blocking` and
//! runs inline on the thread that dispatches IPC. One wedged `adb install` of a
//! 300 MB APK there freezes the window for its whole duration. Every command
//! below is an `async fn`, and every blocking wait inside them is enforced on a
//! worker by [`crate::adb::capture_async`] or `spawn_blocking`.
//!
//! # Every command re-checks who it is talking to
//!
//! A console port is a lease that the pool re-issues the moment a device stops,
//! so `emulator-5554` belongs to the next device to start.
//! [`crate::adb::serial::resolve_device`] asks the console at that port which
//! AVD it is running and refuses if the answer is not the device the caller
//! named. That check is applied to reads too: `list_packages` against a stale
//! port shows the user an app list that is not theirs, and
//! `uninstall_package` against one removes an app from a stranger's emulator.
//!
//! # Fleet install never fails as a batch
//!
//! [`install_apk_fleet`] resolves and installs each device independently and
//! collects a per-device outcome. A device that has stopped, whose port was
//! reused, or that refuses the APK produces one failed row; the other devices
//! still get the app. The container is unpacked **once**, on the host, and
//! shared by every device.

use crate::adb::install::{self, InstallOptions, PackageFilter};
use crate::adb::parse::{InstallResult, PackageEntry, PackageInfo, PackageOrigin};
use crate::adb::serial::{self, Serial};
use crate::adb::shell::{self, Quoting};
use crate::adb::transfer::{
  self as adb_transfer, PullOptions, PushOptions, RemoteKind, TransferOutcome,
};
use crate::adb::{Adb, AdbError, QUICK_TIMEOUT};
use crate::apps::AppsError;
use crate::apps::apk::{
  self, ApkManifest, ContainerKind, InstallContext, InstallDiagnosis, ManifestSource, SkippedSplit,
};
use crate::apps::browse::{self, Listing};
use crate::apps::files::{self, SyncDigests, SyncOptions, SyncPlan};
use crate::apps::install::{
  Prepared, Staging, choose_for_device, extract_entries_async, list_bundle_async, prepare,
  read_manifests, run_install,
};
use crate::apps::label::{self, AppLabel, LabelRequest};
use crate::apps::packages::{self, LaunchResult, VerbOutcome};
use crate::apps::permissions::{self, RuntimePermission};
use crate::apps::sources::SourcePlan;
use crate::apps::transfer;
use crate::device::{Device, DeviceStore};
use futures_util::future::join_all;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use tauri::{AppHandle, Emitter, State};

/// Emitted while a fleet install runs, one per device per phase.
pub const EVENT_INSTALL_PROGRESS: &str = "app-install-progress";
/// Emitted while a folder sync runs, one per file.
pub const EVENT_SYNC_PROGRESS: &str = "folder-sync-progress";

/// How many devices are installed to at once by default.
///
/// An install streams the whole APK to each device, so twenty at once is twenty
/// concurrent uploads competing for the same disk and the same adb server. Four
/// keeps the fleet moving without turning one slow device into a stall for all
/// of them.
pub const DEFAULT_FLEET_CONCURRENCY: usize = 4;

/// Never spawn more than this many concurrent installs, whatever the caller
/// asks for.
const MAX_FLEET_CONCURRENCY: usize = 16;

// ---------------------------------------------------------------------------
// shared plumbing
// ---------------------------------------------------------------------------

/// Resolve a device id to a record, an `adb`, and a serial proved to belong to
/// that device.
async fn target(id: &str, devices: &DeviceStore) -> Result<(Device, Adb, Serial), AppsError> {
  let device = devices
    .get(id)
    .ok_or_else(|| AppsError::UnknownDevice(id.to_string()))?;
  let adb = Adb::detect()?;
  let serial = serial::resolve_device(&adb, &device).await?;
  Ok((device, adb, serial))
}

/// What a device says about itself that an install needs to know.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct DeviceProfile {
  /// `ro.product.cpu.abilist`, comma separated on the device. Captured on this
  /// emulator: `arm64-v8a`.
  pub abis: Vec<String>,
  /// `ro.build.version.sdk`. Captured: `36`.
  pub sdk: Option<u32>,
}

/// Read the two properties an install is judged against.
///
/// Two small `getprop` calls rather than one big one: a bare `getprop` prints
/// 528 properties and ~60 KB on this device, and neither of the other 526 is
/// wanted here.
async fn device_profile(adb: &Adb, serial: &Serial) -> DeviceProfile {
  let abis = getprop(adb, serial, "ro.product.cpu.abilist")
    .await
    .map(|value| apk::parse_abilist(&value))
    .unwrap_or_default();
  // `ro.product.cpu.abilist` is empty on a few very old images; `ro.product.cpu.abi`
  // is the single-value fallback that has always been there.
  let abis = if abis.is_empty() {
    getprop(adb, serial, "ro.product.cpu.abi")
      .await
      .map(|value| apk::parse_abilist(&value))
      .unwrap_or_default()
  } else {
    abis
  };
  let sdk = getprop(adb, serial, "ro.build.version.sdk")
    .await
    .and_then(|value| value.trim().parse().ok());
  DeviceProfile { abis, sdk }
}

async fn getprop(adb: &Adb, serial: &Serial, key: &str) -> Option<String> {
  let args = vec!["getprop".to_string(), key.to_string()];
  let captured = shell::run(adb, serial, &args, Quoting::Quoted, QUICK_TIMEOUT)
    .await
    .ok()?;
  let text = captured.stdout_text();
  (captured.success() && !text.is_empty()).then_some(text)
}

// ---------------------------------------------------------------------------
// inspect
// ---------------------------------------------------------------------------

/// One APK inside whatever the user selected.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ApkPart {
  /// The entry name inside the container, or the file name for a plain APK.
  pub name: String,
  pub size_bytes: u64,
  pub manifest: Option<ApkManifest>,
  /// Why the manifest could not be read, when it could not.
  pub error: Option<String>,
}

/// Everything known about a file before it is installed anywhere.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ApkInspection {
  pub path: String,
  pub file_name: String,
  pub size_bytes: u64,
  pub kind: ContainerKind,
  /// Which tool read the manifests, or [`ManifestSource::None`] when the SDK
  /// has no build-tools and nothing was read.
  pub manifest_source: ManifestSource,
  /// The base APK's manifest, when one could be read.
  pub base: Option<ApkManifest>,
  pub parts: Vec<ApkPart>,
  /// `Android/obb/**` payloads found in a container. Reported, not installed.
  pub obb: Vec<String>,
  /// Anything the user should know before trying to install this.
  pub warnings: Vec<String>,
  /// False when the file cannot be installed at all, in which case `warnings`
  /// says why.
  pub installable: bool,
}

/// Read an APK or an APK container on the host, without touching a device.
///
/// A container is unpacked into a staging directory so every split's manifest
/// can be read, and the staging directory is removed before this returns.
#[tauri::command]
pub async fn inspect_apk(path: String) -> Result<ApkInspection, String> {
  Ok(inspect(&PathBuf::from(path)).await?)
}

async fn inspect(source: &Path) -> Result<ApkInspection, AppsError> {
  let metadata = std::fs::metadata(source).map_err(|e| AppsError::Apk {
    path: source.display().to_string(),
    reason: format!("cannot be read: {e}"),
  })?;
  if !metadata.is_file() {
    return Err(AppsError::Apk {
      path: source.display().to_string(),
      reason: "is a folder, not an APK".to_string(),
    });
  }
  let file_name = source
    .file_name()
    .map(|n| n.to_string_lossy().into_owned())
    .unwrap_or_default();
  let kind = apk::classify_container(&file_name);
  let sdk = crate::sdk::detect_sdk();
  let reader = sdk.as_deref().and_then(apk::find_manifest_reader);

  let mut inspection = ApkInspection {
    path: source.display().to_string(),
    file_name: file_name.clone(),
    size_bytes: metadata.len(),
    kind,
    manifest_source: reader.as_ref().map_or(ManifestSource::None, |r| r.source),
    base: None,
    parts: Vec::new(),
    obb: Vec::new(),
    warnings: Vec::new(),
    installable: true,
  };

  if reader.is_none() {
    inspection.warnings.push(
      "This SDK has no build-tools, so aapt2 is not available and the APK's manifest cannot be \
       read before installing. The install will still work; the package name and version will \
       only be known once it has landed."
        .to_string(),
    );
  }

  match kind {
    ContainerKind::Unsupported => {
      inspection.installable = false;
      inspection.warnings.push(format!(
        "{file_name} is not an APK or an APK bundle. EmuFleet installs .apk files and .apks, \
         .xapk, .apkm and .zip containers of them."
      ));
      return Ok(inspection);
    }
    ContainerKind::Apk => {
      let manifest = read_manifests(&reader, &[source.to_path_buf()])
        .await
        .pop()
        .unwrap_or_else(|| Err(apk::NO_MANIFEST_READER.to_string()));
      inspection.parts.push(ApkPart {
        name: file_name,
        size_bytes: metadata.len(),
        manifest: manifest.as_ref().ok().cloned(),
        error: manifest.as_ref().err().cloned(),
      });
      inspection.base = manifest.ok();
    }
    _ => {
      let entries = list_bundle_async(source).await?;
      let plan = apk::plan_bundle(&entries);
      inspection.obb = plan.obb.clone();
      if !plan.obb.is_empty() {
        inspection.warnings.push(format!(
          "This bundle carries {} OBB expansion file(s). EmuFleet installs the APKs; the OBB \
           files have to be pushed to /sdcard/Android/obb/<package>/ separately.",
          plan.obb.len()
        ));
      }
      if plan.apks.is_empty() {
        inspection.installable = false;
        inspection.warnings.push(format!(
          "{file_name} is a ZIP archive but holds no APK. If it came from APKMirror it may be an \
           encrypted .apkm, which cannot be read."
        ));
        return Ok(inspection);
      }
      let staging = Staging::create()?;
      let extracted =
        extract_entries_async(source, plan.apks.clone(), staging.path.clone()).await?;
      let manifests = read_manifests(&reader, &extracted).await;
      for ((entry, file), manifest) in plan.apks.iter().zip(extracted.iter()).zip(manifests) {
        let size = std::fs::metadata(file).map(|m| m.len()).unwrap_or(0);
        if inspection.base.is_none()
          && let Ok(manifest) = &manifest
          && !manifest.is_split()
        {
          inspection.base = Some(manifest.clone());
        }
        inspection.parts.push(ApkPart {
          name: entry.clone(),
          size_bytes: size,
          manifest: manifest.as_ref().ok().cloned(),
          error: manifest.as_ref().err().cloned(),
        });
      }
      if inspection.base.is_none() && reader.is_some() {
        inspection.installable = false;
        inspection.warnings.push(
          "None of the APKs in this container is a base APK — every one of them declares a \
           split= name. A split set cannot be installed without its base."
            .to_string(),
        );
      }
    }
  }
  Ok(inspection)
}

/// What one device did with one APK.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DeviceInstallOutcome {
  pub device_id: String,
  pub device_name: String,
  pub success: bool,
  /// The package the APK declares, when it could be read host-side.
  pub package: Option<String>,
  pub diagnosis: InstallDiagnosis,
  /// How many APKs were sent (1 for a plain APK, more for a split set).
  pub installed_parts: usize,
  /// Splits deliberately left out, with the reason.
  pub skipped_parts: Vec<SkippedSplit>,
  pub duration_ms: u64,
}

/// A fleet install, device by device.
#[derive(Debug, Clone, serde::Serialize)]
pub struct FleetInstallReport {
  pub package: Option<String>,
  pub total: usize,
  pub succeeded: usize,
  pub failed: usize,
  pub results: Vec<DeviceInstallOutcome>,
  /// Host-side warnings that apply to every device (OBB files, no aapt2).
  pub warnings: Vec<String>,
  pub duration_ms: u64,
}

/// One step of a fleet install, for the UI's progress list.
#[derive(Debug, Clone, serde::Serialize)]
pub struct InstallProgress {
  pub device_id: String,
  pub device_name: String,
  /// `resolving`, `checking`, `uploading`, `done`, `failed`.
  pub phase: String,
  pub message: String,
  pub done: usize,
  pub total: usize,
}

fn emit_install(app: &AppHandle, payload: InstallProgress) {
  if let Err(e) = app.emit(EVENT_INSTALL_PROGRESS, payload) {
    log::warn!("could not emit {EVENT_INSTALL_PROGRESS}: {e}");
  }
}

/// `path` and then the other APKs of the same app, as host paths.
fn sources(path: String, parts: Option<Vec<String>>) -> Vec<PathBuf> {
  std::iter::once(path)
    .chain(parts.unwrap_or_default())
    .map(PathBuf::from)
    .collect()
}

/// Split the files of one drop into install sets: each bundle alone, plain
/// APKs grouped by app with the base first, and the files that are not apps.
#[tauri::command]
pub async fn plan_install_sources(paths: Vec<String>) -> Result<SourcePlan, String> {
  Ok(crate::apps::sources::plan_sources(&paths).await?)
}

/// Install an APK, a split set or a bundle on one device.
///
/// `parts` are the other APKs of a loose split set; `path` and `parts` install
/// together as one app.
#[tauri::command]
pub async fn install_apk(
  app: AppHandle,
  id: String,
  path: String,
  options: Option<InstallOptions>,
  parts: Option<Vec<String>>,
  devices: State<'_, DeviceStore>,
) -> Result<DeviceInstallOutcome, String> {
  // The device lookup comes first. Unpacking a bundle is hundreds of megabytes
  // of inflate, and spending it before finding out the device is gone is pure
  // waste.
  let device = devices
    .get(&id)
    .ok_or_else(|| AppsError::UnknownDevice(id.clone()))?;
  let prepared = Arc::new(prepare(&sources(path, parts)).await?);
  let options = options.unwrap_or_default();
  let outcome = install_to(&app, device, prepared, &options, 1, 1).await;
  Ok(outcome)
}

/// Install one APK across a set of devices, concurrently.
///
/// The container is unpacked once. Each device is resolved and installed
/// independently, so a device that stopped, whose console port was reused, or
/// that refuses the APK produces one failed row and nothing else changes.
#[tauri::command]
pub async fn install_apk_fleet(
  app: AppHandle,
  ids: Vec<String>,
  path: String,
  options: Option<InstallOptions>,
  concurrency: Option<usize>,
  parts: Option<Vec<String>>,
  devices: State<'_, DeviceStore>,
) -> Result<FleetInstallReport, String> {
  let started = Instant::now();
  // Duplicates are dropped rather than obeyed: two concurrent `pm install`
  // sessions on one device race for the same package and one of them loses,
  // and a UI that sends an id twice never meant "install it twice".
  let ids = dedupe(ids);
  if ids.is_empty() {
    return Err(AppsError::Rejected("No devices were selected.".to_string()).into());
  }
  // Resolve the records before unpacking anything. A container is hundreds of
  // megabytes of inflate, and there is no point spending it on a list of ids
  // that names no device at all.
  let targets: Vec<Option<Device>> = ids.iter().map(|id| devices.get(id)).collect();
  if targets.iter().all(Option::is_none) {
    return Err(
      AppsError::Rejected(
        "None of the selected devices is in the list any more. Refresh and try again.".to_string(),
      )
      .into(),
    );
  }

  let prepared = Arc::new(prepare(&sources(path, parts)).await?);
  let options = options.unwrap_or_default();

  let limit = concurrency
    .unwrap_or(DEFAULT_FLEET_CONCURRENCY)
    .clamp(1, MAX_FLEET_CONCURRENCY);
  let permits = Arc::new(tokio::sync::Semaphore::new(limit));
  let total = ids.len();

  let tasks = ids
    .iter()
    .zip(targets)
    .enumerate()
    .map(|(index, (id, record))| {
      let app = app.clone();
      let prepared = Arc::clone(&prepared);
      let permits = Arc::clone(&permits);
      let options = options.clone();
      let id = id.clone();
      async move {
        let Some(device) = record else {
          let name = id.clone();
          let error = AppsError::UnknownDevice(id.clone());
          emit_install(
            &app,
            InstallProgress {
              device_id: id.clone(),
              device_name: name.clone(),
              phase: "failed".to_string(),
              message: error.to_string(),
              done: index + 1,
              total,
            },
          );
          return failed_outcome(&id, &name, None, error.to_string(), 0);
        };
        // A closed semaphore is impossible here (nothing closes it), so the
        // permit is taken with an `expect`-free fallback that still runs.
        let _permit = permits.acquire().await;
        install_to(&app, device, prepared, &options, index + 1, total).await
      }
    });

  let results: Vec<DeviceInstallOutcome> = join_all(tasks).await;
  let succeeded = results.iter().filter(|r| r.success).count();
  Ok(FleetInstallReport {
    package: prepared.base.as_ref().and_then(|m| m.package.clone()),
    total: results.len(),
    failed: results.len() - succeeded,
    succeeded,
    results,
    warnings: prepared.warnings.clone(),
    duration_ms: started.elapsed().as_millis() as u64,
  })
}

fn failed_outcome(
  device_id: &str,
  device_name: &str,
  package: Option<String>,
  message: String,
  duration_ms: u64,
) -> DeviceInstallOutcome {
  DeviceInstallOutcome {
    device_id: device_id.to_string(),
    device_name: device_name.to_string(),
    success: false,
    package,
    diagnosis: InstallDiagnosis {
      code: None,
      summary: message.clone(),
      hint: None,
      i18n_key: "apps.install.errors.host".to_string(),
      raw: message,
    },
    installed_parts: 0,
    skipped_parts: Vec::new(),
    duration_ms,
  }
}

async fn install_to(
  app: &AppHandle,
  device: Device,
  prepared: Arc<Prepared>,
  options: &InstallOptions,
  index: usize,
  total: usize,
) -> DeviceInstallOutcome {
  let started = Instant::now();
  let id = device.id.clone();
  let name = device.display_name.clone();
  let package = prepared.base.as_ref().and_then(|m| m.package.clone());

  emit_install(
    app,
    InstallProgress {
      device_id: id.clone(),
      device_name: name.clone(),
      phase: "resolving".to_string(),
      message: format!("Checking {name} is still the device it was."),
      done: index.saturating_sub(1),
      total,
    },
  );

  let adb = match Adb::detect() {
    Ok(adb) => adb,
    Err(e) => {
      let message = AppsError::Adb(e).to_string();
      emit_failure(app, &id, &name, &message, index, total);
      return failed_outcome(&id, &name, package, message, elapsed_ms(started));
    }
  };
  let serial = match serial::resolve_device(&adb, &device).await {
    Ok(serial) => serial,
    Err(e) => {
      let message = e.to_string();
      emit_failure(app, &id, &name, &message, index, total);
      return failed_outcome(&id, &name, package, message, elapsed_ms(started));
    }
  };

  emit_install(
    app,
    InstallProgress {
      device_id: id.clone(),
      device_name: name.clone(),
      phase: "checking".to_string(),
      message: format!("Reading {name}'s architecture."),
      done: index.saturating_sub(1),
      total,
    },
  );
  let profile = device_profile(&adb, &serial).await;

  let context = InstallContext {
    package: package.clone(),
    apk_abis: prepared.base.as_ref().map(|m| m.abis()).unwrap_or_default(),
    device_abis: profile.abis.clone(),
    apk_min_sdk: prepared.base.as_ref().and_then(|m| m.min_sdk),
    apk_target_sdk: prepared.base.as_ref().and_then(|m| m.target_sdk),
    device_sdk: profile.sdk,
    device_name: Some(name.clone()),
  };

  // Choose which APKs this device gets. For a plain APK there is nothing to
  // choose; for a split set, sending a foreign-ABI split is what produces
  // INSTALL_FAILED_NO_MATCHING_ABIS after the whole upload, and sending none
  // installs an app with no native code.
  let (apks, skipped) = match choose_for_device(&prepared, &profile.abis) {
    Ok(chosen) => chosen,
    Err(refusal) => {
      let diagnosis = apk::diagnose(
        &InstallResult {
          success: false,
          code: Some("INSTALL_FAILED_NO_MATCHING_ABIS".to_string()),
          message: refusal.to_string(),
        },
        &InstallContext {
          apk_abis: refusal.available.clone(),
          ..context.clone()
        },
      );
      emit_failure(app, &id, &name, &diagnosis.summary, index, total);
      return DeviceInstallOutcome {
        device_id: id,
        device_name: name,
        success: false,
        package,
        diagnosis,
        installed_parts: 0,
        skipped_parts: Vec::new(),
        duration_ms: elapsed_ms(started),
      };
    }
  };

  // The refusal that costs no upload: the base APK's own native code cannot run
  // here, so no combination of splits will help.
  if let Some(base) = &prepared.base {
    let check = apk::check_abi(&base.abis(), &profile.abis);
    if !check.compatible && !profile.abis.is_empty() {
      let diagnosis = apk::diagnose(
        &InstallResult {
          success: false,
          code: Some("INSTALL_FAILED_NO_MATCHING_ABIS".to_string()),
          message: format!(
            "Refused before uploading: the APK ships {} and {name} runs {}.",
            base.abis().join(", "),
            profile.abis.join(", ")
          ),
        },
        &context,
      );
      emit_failure(app, &id, &name, &diagnosis.summary, index, total);
      return DeviceInstallOutcome {
        device_id: id,
        device_name: name,
        success: false,
        package,
        diagnosis,
        installed_parts: 0,
        skipped_parts: skipped,
        duration_ms: elapsed_ms(started),
      };
    }
  }

  if apks.is_empty() {
    let message = format!(
      "Nothing in this bundle can be installed on {name}: every APK in it was for another \
       architecture."
    );
    emit_failure(app, &id, &name, &message, index, total);
    let mut outcome = failed_outcome(&id, &name, package, message, elapsed_ms(started));
    outcome.skipped_parts = skipped;
    return outcome;
  }

  emit_install(
    app,
    InstallProgress {
      device_id: id.clone(),
      device_name: name.clone(),
      phase: "uploading".to_string(),
      message: if apks.len() == 1 {
        format!("Installing on {name}.")
      } else {
        format!("Installing {} parts on {name}.", apks.len())
      },
      done: index.saturating_sub(1),
      total,
    },
  );

  let result = run_install(&adb, &serial, &apks, options).await;
  let (result, parts) = match result {
    Ok(result) => (result, apks.len()),
    Err(e) => (
      InstallResult {
        success: false,
        code: None,
        message: e.to_string(),
      },
      0,
    ),
  };
  let diagnosis = apk::diagnose(&result, &context);
  emit_install(
    app,
    InstallProgress {
      device_id: id.clone(),
      device_name: name.clone(),
      phase: if result.success { "done" } else { "failed" }.to_string(),
      message: diagnosis.summary.clone(),
      done: index,
      total,
    },
  );
  DeviceInstallOutcome {
    device_id: id,
    device_name: name,
    success: result.success,
    package,
    diagnosis,
    installed_parts: if result.success { parts } else { 0 },
    skipped_parts: skipped,
    duration_ms: elapsed_ms(started),
  }
}

fn emit_failure(app: &AppHandle, id: &str, name: &str, message: &str, index: usize, total: usize) {
  emit_install(
    app,
    InstallProgress {
      device_id: id.to_string(),
      device_name: name.to_string(),
      phase: "failed".to_string(),
      message: message.to_string(),
      done: index,
      total,
    },
  );
}

fn elapsed_ms(started: Instant) -> u64 {
  started.elapsed().as_millis() as u64
}

/// Keep the first occurrence of each id, in the caller's order. Pure.
fn dedupe(ids: Vec<String>) -> Vec<String> {
  let mut seen = std::collections::BTreeSet::new();
  ids
    .into_iter()
    .filter(|id| seen.insert(id.clone()))
    .collect()
}

// ---------------------------------------------------------------------------
// package management
// ---------------------------------------------------------------------------

/// List the packages on a device.
///
/// `system` on each row is read from the APK path, not from the filter flag:
/// `pm list packages -s` still reports a `/data/app/…` path for a system app
/// that has been updated, so the flag alone cannot tell them apart.
#[tauri::command]
pub async fn list_packages(
  id: String,
  filter: Option<PackageFilter>,
  with_uid: Option<bool>,
  devices: State<'_, DeviceStore>,
) -> Result<Vec<PackageEntry>, String> {
  let (_, adb, serial) = target(&id, &devices).await?;
  Ok(
    install::list_packages(
      &adb,
      &serial,
      filter.unwrap_or_default(),
      with_uid.unwrap_or(true),
    )
    .await
    .map_err(AppsError::from)?,
  )
}

/// Everything known about one installed package.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PackageDetails {
  #[serde(flatten)]
  pub info: PackageInfo,
  /// The activity `am start -n` would use, when the app has one.
  pub launch_component: Option<String>,
  /// True when the app is installed but has no launcher activity, which is a
  /// normal state for libraries, test APKs and service-only apps.
  pub launchable: bool,
  /// Runtime permissions for user 0, by name.
  pub permissions: Vec<RuntimePermission>,
}

/// Describe one package.
///
/// `installed: false` is a normal answer, not an error: `dumpsys package
/// <unknown>` exits 0 and prints `Unable to find package: …`.
#[tauri::command]
pub async fn package_details(
  id: String,
  package: String,
  devices: State<'_, DeviceStore>,
) -> Result<PackageDetails, String> {
  let (_, adb, serial) = target(&id, &devices).await?;
  let dump = install::package_dump(&adb, &serial, &package)
    .await
    .map_err(AppsError::from)?;
  let info = crate::adb::parse::parse_package_info(&dump);
  let launch_component = if info.installed {
    match packages::resolve_launch_activity(&adb, &serial, &package, None).await? {
      packages::ResolvedActivity::Found(component) => Some(component),
      packages::ResolvedActivity::None => None,
    }
  } else {
    None
  };
  Ok(PackageDetails {
    launchable: launch_component.is_some(),
    launch_component,
    permissions: permissions::parse_runtime_permissions(&dump),
    info,
  })
}

/// Grant or revoke one runtime permission.
#[tauri::command]
pub async fn set_package_permission(
  id: String,
  package: String,
  permission: String,
  granted: bool,
  devices: State<'_, DeviceStore>,
) -> Result<VerbOutcome, String> {
  let (_, adb, serial) = target(&id, &devices).await?;
  Ok(permissions::set_permission(&adb, &serial, &package, &permission, granted).await?)
}

/// What an uninstall did.
#[derive(Debug, Clone, serde::Serialize)]
pub struct UninstallOutcome {
  pub success: bool,
  pub package: String,
  pub diagnosis: InstallDiagnosis,
}

/// Remove a package.
///
/// `keep_data` is adb's own `-k`. The failure is diagnosed the same way an
/// install is, because `uninstall` speaks the same `DELETE_FAILED_*` language —
/// captured live: `Failure [DELETE_FAILED_INTERNAL_ERROR]` on stdout, exit 1,
/// for a package that is not installed.
#[tauri::command]
pub async fn uninstall_package(
  id: String,
  package: String,
  keep_data: Option<bool>,
  devices: State<'_, DeviceStore>,
) -> Result<UninstallOutcome, String> {
  let (device, adb, serial) = target(&id, &devices).await?;
  // An app that shipped with the image cannot be removed, and for an updated
  // one `adb uninstall` removes only the update. Both have to be said.
  let origin = install::package_info(&adb, &serial, &package)
    .await
    .ok()
    .and_then(|info| info.origin);
  if origin == Some(PackageOrigin::System) {
    return Err(
      AppsError::Rejected(format!(
        "{package} is part of the system image and cannot be removed. Disable it instead."
      ))
      .into(),
    );
  }
  let result = install::uninstall(&adb, &serial, &package, keep_data.unwrap_or(false))
    .await
    .map_err(AppsError::from)?;
  let mut diagnosis = apk::diagnose(
    &result,
    &InstallContext {
      package: Some(package.clone()),
      device_name: Some(device.display_name.clone()),
      ..InstallContext::default()
    },
  );
  if result.success {
    diagnosis.summary = uninstall_summary(&package, &device.display_name, origin);
    diagnosis.i18n_key = "apps.uninstall.success".to_string();
  }
  Ok(UninstallOutcome {
    success: result.success,
    package,
    diagnosis,
  })
}

/// What a successful uninstall did. Pure.
fn uninstall_summary(package: &str, device: &str, origin: Option<PackageOrigin>) -> String {
  if origin == Some(PackageOrigin::UpdatedSystem) {
    format!(
      "The update to {package} was removed from {device}. The version from the system image \
       stays."
    )
  } else {
    format!("{package} was removed from {device}.")
  }
}

/// Delete a package's data and cache.
#[tauri::command]
pub async fn clear_package_data(
  id: String,
  package: String,
  cache_only: Option<bool>,
  user: Option<u32>,
  devices: State<'_, DeviceStore>,
) -> Result<VerbOutcome, String> {
  let (_, adb, serial) = target(&id, &devices).await?;
  Ok(packages::clear_data(&adb, &serial, &package, cache_only.unwrap_or(false), user).await?)
}

/// Stop a package and everything it is running.
///
/// `confirm` defaults to true, and it is not decoration: `am force-stop` prints
/// nothing and exits 0 for a package the device has never heard of, so without
/// a prior existence check this command would report success for a typo.
#[tauri::command]
pub async fn force_stop_package(
  id: String,
  package: String,
  user: Option<u32>,
  confirm: Option<bool>,
  devices: State<'_, DeviceStore>,
) -> Result<VerbOutcome, String> {
  let (_, adb, serial) = target(&id, &devices).await?;
  Ok(packages::force_stop(&adb, &serial, &package, user, confirm.unwrap_or(true)).await?)
}

/// Open an app.
///
/// With no `component`, the launcher activity is resolved with
/// `cmd package resolve-activity --brief` first. An app with no launcher
/// activity is reported as such rather than as a failure.
#[tauri::command]
pub async fn launch_package(
  id: String,
  package: String,
  component: Option<String>,
  user: Option<u32>,
  devices: State<'_, DeviceStore>,
) -> Result<LaunchResult, String> {
  let (_, adb, serial) = target(&id, &devices).await?;
  Ok(packages::launch(&adb, &serial, &package, component.as_deref(), user).await?)
}

/// Turn a package on or off.
///
/// Off uses `pm disable-user`, not `pm disable`: plain `disable` needs a
/// privileged caller and fails from `adb shell` for ordinary apps.
#[tauri::command]
pub async fn set_package_enabled(
  id: String,
  package: String,
  enabled: bool,
  user: Option<u32>,
  devices: State<'_, DeviceStore>,
) -> Result<VerbOutcome, String> {
  let (_, adb, serial) = target(&id, &devices).await?;
  Ok(packages::set_enabled(&adb, &serial, &package, enabled, user).await?)
}

// ---------------------------------------------------------------------------
// file transfer
// ---------------------------------------------------------------------------

/// A finished transfer, plus anything the destination implies.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TransferReport {
  #[serde(flatten)]
  pub outcome: TransferOutcome,
  /// Set when the guest path is on the emulated storage volume, which is
  /// case-insensitive, ignores `chmod`, and is mounted `noexec`.
  pub storage_note: Option<String>,
}

/// What a push or pull from the Files section did.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum TransferResult {
  Done(TransferReport),
  /// Nothing was copied: `path` exists and `overwrite` was not set.
  Exists {
    path: String,
  },
  /// The user stopped it. A pull removes its partial file.
  Stopped,
}

/// Copy a host file or folder onto a device.
///
/// A file at the landing path is not replaced unless `overwrite` is set.
/// Progress arrives on `file-transfer-progress`; [`stop_file_transfer`] ends
/// the copy.
#[tauri::command]
pub async fn push_file(
  app: AppHandle,
  id: String,
  local_path: String,
  remote_path: String,
  only_if_newer: Option<bool>,
  overwrite: Option<bool>,
  devices: State<'_, DeviceStore>,
) -> Result<TransferResult, String> {
  let (_, adb, serial) = target(&id, &devices).await?;
  let local = PathBuf::from(&local_path);
  let remote_is_folder = matches!(
    adb_transfer::remote_kind(&adb, &serial, &remote_path)
      .await
      .map_err(AppsError::from)?,
    RemoteKind::Folder
  );
  let landing = transfer::push_target(&remote_path, remote_is_folder, &local);
  if !overwrite.unwrap_or(false)
    && local.is_file()
    && adb_transfer::remote_kind(&adb, &serial, &landing)
      .await
      .map_err(AppsError::from)?
      != RemoteKind::Missing
  {
    return Ok(TransferResult::Exists { path: landing });
  }
  let done = Arc::new(AtomicBool::new(false));
  transfer::watch(
    app,
    id.clone(),
    adb.clone(),
    serial.clone(),
    transfer::Direction::Push { target: landing },
    adb_transfer::host_size(&local),
    Arc::clone(&done),
  );
  let result = adb_transfer::push_as(
    &adb,
    &serial,
    &local,
    &remote_path,
    PushOptions {
      only_if_newer: only_if_newer.unwrap_or(false),
    },
    &transfer::transfer_id(&id),
  )
  .await;
  done.store(true, Ordering::SeqCst);
  match result {
    Ok(outcome) => Ok(TransferResult::Done(TransferReport {
      storage_note: files::storage_note(&remote_path),
      outcome,
    })),
    Err(AdbError::Stopped { .. }) => Ok(TransferResult::Stopped),
    Err(error) => Err(AppsError::from(error).into()),
  }
}

/// Copy a file or folder off a device.
///
/// A file at the landing path is not replaced unless `overwrite` is set.
/// Progress arrives on `file-transfer-progress`; [`stop_file_transfer`] ends
/// the copy.
#[tauri::command]
pub async fn pull_file(
  app: AppHandle,
  id: String,
  remote_path: String,
  local_path: String,
  preserve_metadata: Option<bool>,
  overwrite: Option<bool>,
  devices: State<'_, DeviceStore>,
) -> Result<TransferResult, String> {
  let (_, adb, serial) = target(&id, &devices).await?;
  let local = PathBuf::from(&local_path);
  let landing = transfer::pull_target(&local, local.is_dir(), &remote_path);
  if !overwrite.unwrap_or(false) && landing.is_file() {
    return Ok(TransferResult::Exists {
      path: landing.display().to_string(),
    });
  }
  let total = match adb_transfer::remote_kind(&adb, &serial, &remote_path).await {
    Ok(RemoteKind::File { bytes }) => Some(bytes),
    _ => None,
  };
  let done = Arc::new(AtomicBool::new(false));
  transfer::watch(
    app,
    id.clone(),
    adb.clone(),
    serial.clone(),
    transfer::Direction::Pull {
      target: landing.clone(),
    },
    total,
    Arc::clone(&done),
  );
  let result = adb_transfer::pull_as(
    &adb,
    &serial,
    &remote_path,
    &local,
    PullOptions {
      preserve_metadata: preserve_metadata.unwrap_or(false),
    },
    &transfer::transfer_id(&id),
  )
  .await;
  done.store(true, Ordering::SeqCst);
  match result {
    Ok(outcome) => Ok(TransferResult::Done(TransferReport {
      storage_note: files::storage_note(&remote_path),
      outcome,
    })),
    Err(AdbError::Stopped { .. }) => {
      if landing.is_file() {
        let _ = std::fs::remove_file(&landing);
      }
      Ok(TransferResult::Stopped)
    }
    Err(error) => Err(AppsError::from(error).into()),
  }
}

/// The names of installed apps, for the rows of the app list on screen.
///
/// Read from each base APK and kept by package and version code
/// ([`label::Labels`]), so a row that comes back costs nothing. An app with no
/// readable label gets `None`.
#[tauri::command]
pub async fn read_app_labels(
  id: String,
  apps: Vec<LabelRequest>,
  devices: State<'_, DeviceStore>,
) -> Result<Vec<AppLabel>, String> {
  if apps.len() > label::MAX_APPS {
    return Err(format!(
      "Ask for at most {} app names at a time.",
      label::MAX_APPS
    ));
  }
  for app in &apps {
    label::check_apk_path(&app.apk_path)?;
  }
  let (_, adb, serial) = target(&id, &devices).await?;
  Ok(label::labels().read_all(&adb, &serial, apps).await)
}

/// Stop the push, pull or folder sync a device is running. False when none
/// was running.
#[tauri::command]
pub async fn stop_file_transfer(id: String) -> Result<bool, String> {
  // The flag first, so the sync sees it when the push in flight ends.
  let syncing = transfer::stop_sync(&id);
  let copying = adb_transfer::stop(&transfer::transfer_id(&id));
  Ok(syncing || copying)
}

/// What a path on the device holds: a folder's entries, or that it is a file.
#[tauri::command]
pub async fn list_guest_folder(
  id: String,
  path: String,
  devices: State<'_, DeviceStore>,
) -> Result<Listing, String> {
  let (_, adb, serial) = target(&id, &devices).await?;
  Ok(browse::list(&adb, &serial, &path).await?)
}

/// One file a sync could not push.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SyncFailure {
  pub rel: String,
  pub remote: String,
  pub reason: String,
}

/// What a folder sync did.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SyncReport {
  pub device_id: String,
  pub device_name: String,
  pub local_dir: String,
  pub remote_dir: String,
  /// Everything the sync decided before it sent anything.
  pub plan: SyncPlan,
  pub pushed: usize,
  pub bytes_pushed: u64,
  pub failures: Vec<SyncFailure>,
  pub removed: usize,
  pub remove_failed: Vec<String>,
  /// True when nothing was sent because the caller asked for a preview.
  pub dry_run: bool,
  /// True when Stop ended the sync. Files after the one in flight were not
  /// sent, and nothing was removed.
  pub stopped: bool,
  pub storage_note: Option<String>,
  pub duration_ms: u64,
}

/// One file's step of a sync, for the UI's progress bar.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SyncProgress {
  pub device_id: String,
  pub rel: String,
  pub done: usize,
  pub total: usize,
  pub bytes_done: u64,
  pub bytes_total: u64,
  pub failed: bool,
}

/// Mirror a host folder onto a device folder, skipping what has not changed.
///
/// One way only: nothing on the device is copied back. Files the host no longer
/// has are removed only when `delete_extraneous` is set.
///
/// The comparison defaults to size plus mtime, which is trustworthy because
/// `adb push` reproduces the host mtime on the device to the second — measured
/// on this machine. `compare: "checksum"` runs `sha256sum` on the device for a
/// stricter answer.
///
/// A destination on `/sdcard` is case-insensitive, so two host names differing
/// only in case would silently become one file. That is detected in the plan
/// and refused unless `allow_case_collisions` is set.
///
/// `stop_file_transfer` ends it: the file in flight stops, no next file
/// starts and nothing is removed. A stop before the plan is made returns an
/// empty plan.
#[tauri::command]
pub async fn sync_folder(
  app: AppHandle,
  id: String,
  local_dir: String,
  remote_dir: String,
  options: Option<SyncOptions>,
  dry_run: Option<bool>,
  devices: State<'_, DeviceStore>,
) -> Result<SyncReport, String> {
  let started = Instant::now();
  let (device, adb, serial) = target(&id, &devices).await?;
  let remote_dir = files::validate_guest_dir(&remote_dir)?;
  let local_root = PathBuf::from(&local_dir);
  let dry_run = dry_run.unwrap_or(false);
  let run = transfer::SyncRun::begin(&id)?;

  let mut options = options.unwrap_or_default();
  // The caller cannot know this; it comes from the destination.
  options.target_is_case_insensitive = files::is_fuse_storage_path(&remote_dir);
  let mut report = SyncReport {
    device_id: id.clone(),
    device_name: device.display_name.clone(),
    local_dir: local_root.display().to_string(),
    remote_dir: remote_dir.clone(),
    plan: SyncPlan::default(),
    pushed: 0,
    bytes_pushed: 0,
    failures: Vec::new(),
    removed: 0,
    remove_failed: Vec::new(),
    dry_run,
    stopped: false,
    storage_note: files::storage_note(&remote_dir),
    duration_ms: 0,
  };
  let stopped = |mut report: SyncReport| {
    report.stopped = true;
    report.duration_ms = elapsed_ms(started);
    Ok(report)
  };

  let host_files = {
    let root = local_root.clone();
    tauri::async_runtime::spawn_blocking(move || files::walk_host_dir(&root))
      .await
      .unwrap_or_else(|_| {
        Err(AppsError::Io(
          "Reading the folder was cancelled.".to_string(),
        ))
      })?
  };
  if run.stopped() {
    return stopped(report);
  }
  let remote_files = files::list_guest_dir(&adb, &serial, &remote_dir).await?;
  if run.stopped() {
    return stopped(report);
  }

  let digests = if options.compare == files::SyncCompare::Checksum {
    SyncDigests {
      host: files::host_digests(host_files.clone()).await?,
      remote: files::guest_digests(&adb, &serial, &remote_dir).await?,
    }
  } else {
    SyncDigests::default()
  };

  if run.stopped() {
    return stopped(report);
  }
  report.plan = files::plan_sync(&host_files, &remote_files, &remote_dir, &options, &digests);

  if !report.plan.is_runnable(&options) {
    return Err(
      report
        .plan
        .refusal()
        .unwrap_or_else(|| "The sync cannot run as planned.".to_string()),
    );
  }
  if dry_run {
    report.duration_ms = elapsed_ms(started);
    return Ok(report);
  }

  // Taken out of the report so the loop can record progress into it as it goes.
  let uploads = report.plan.upload.clone();
  let total = uploads.len();
  let bytes_total = report.plan.upload_bytes;
  let transfer_id = transfer::transfer_id(&id);
  for (index, upload) in uploads.iter().enumerate() {
    if run.stopped() {
      report.stopped = true;
      break;
    }
    let result = adb_transfer::push_as(
      &adb,
      &serial,
      Path::new(&upload.local),
      &upload.remote,
      PushOptions::default(),
      &transfer_id,
    )
    .await;
    let failed = match result {
      Ok(_) => {
        report.pushed += 1;
        report.bytes_pushed = report.bytes_pushed.saturating_add(upload.size);
        false
      }
      Err(AdbError::Stopped { .. }) => {
        report.stopped = true;
        break;
      }
      Err(e) => {
        // One unwritable file must not abandon the rest of the folder.
        report.failures.push(SyncFailure {
          rel: upload.rel.clone(),
          remote: upload.remote.clone(),
          reason: e.to_string(),
        });
        true
      }
    };
    if let Err(e) = app.emit(
      EVENT_SYNC_PROGRESS,
      SyncProgress {
        device_id: id.clone(),
        rel: upload.rel.clone(),
        done: index + 1,
        total,
        bytes_done: report.bytes_pushed,
        bytes_total,
        failed,
      },
    ) {
      log::warn!("could not emit {EVENT_SYNC_PROGRESS}: {e}");
    }
  }

  let doomed = report.plan.remove.clone();
  if !report.stopped && !doomed.is_empty() {
    // Deliberately not `?`. Every upload has already landed at this point, and
    // throwing the whole report away because a `rm` timed out would leave the
    // user with no idea what did get synced.
    let failed = match files::remove_guest_files(&adb, &serial, &doomed).await {
      Ok(failed) => failed,
      Err(e) => {
        log::warn!("could not remove extraneous files under {remote_dir}: {e}");
        doomed.clone()
      }
    };
    report.removed = doomed.len().saturating_sub(failed.len());
    report.remove_failed = failed;
  }
  report.duration_ms = elapsed_ms(started);
  Ok(report)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::apps::apk::BundleEntry;

  /// `#[serde(flatten)]` is easy to get wrong and impossible to notice from
  /// Rust: a nested object instead of a flat one silently breaks every field of
  /// `PackageDetails` in `src/types/apps.ts`. Pin the wire shape.
  #[test]
  fn package_details_flattens_the_package_info_onto_one_object() {
    let details = PackageDetails {
      info: PackageInfo {
        installed: true,
        package: Some("com.a".to_string()),
        version_name: Some("1.0".to_string()),
        version_code: Some(7),
        installer: None,
        min_sdk: Some(21),
        target_sdk: Some(36),
        code_path: Some("/data/app/x".to_string()),
        primary_cpu_abi: Some("arm64-v8a".to_string()),
        first_install_time: None,
        last_update_time: None,
        origin: Some(crate::adb::parse::PackageOrigin::User),
        enabled: Some(true),
      },
      launch_component: Some("com.a/.Main".to_string()),
      launchable: true,
      permissions: Vec::new(),
    };
    let value: serde_json::Value = serde_json::to_value(&details).expect("encode");
    let object = value.as_object().expect("an object");
    assert_eq!(object.get("installed"), Some(&serde_json::json!(true)));
    assert_eq!(object.get("package"), Some(&serde_json::json!("com.a")));
    assert_eq!(object.get("version_code"), Some(&serde_json::json!(7)));
    assert_eq!(
      object.get("launch_component"),
      Some(&serde_json::json!("com.a/.Main"))
    );
    assert!(
      object.get("info").is_none(),
      "flatten means no nesting: {value}"
    );
  }

  /// Uninstall of an updated system app removes only the update, and the
  /// result must not say the app is gone.
  #[test]
  fn an_updated_system_app_uninstall_says_the_factory_copy_stays() {
    let summary = uninstall_summary("com.docs", "Pixel", Some(PackageOrigin::UpdatedSystem));
    assert!(summary.contains("update"), "{summary}");
    assert!(summary.contains("stays"), "{summary}");
    let plain = uninstall_summary("com.a", "Pixel", Some(PackageOrigin::User));
    assert_eq!(plain, "com.a was removed from Pixel.");
  }

  #[test]
  fn a_transfer_report_flattens_the_outcome_and_carries_the_storage_note() {
    let report = TransferReport {
      outcome: TransferOutcome {
        files: 1,
        skipped: 0,
        bytes: Some(15),
        elapsed: Some("0.001s".to_string()),
        detail: "1 file pushed".to_string(),
      },
      storage_note: Some("note".to_string()),
    };
    let value: serde_json::Value = serde_json::to_value(&report).expect("encode");
    let object = value.as_object().expect("an object");
    assert_eq!(object.get("files"), Some(&serde_json::json!(1)));
    assert_eq!(object.get("bytes"), Some(&serde_json::json!(15)));
    assert_eq!(object.get("storage_note"), Some(&serde_json::json!("note")));
    assert!(object.get("outcome").is_none(), "{value}");
  }

  /// `src/types/apps.ts` reads `status` and the report fields on one object.
  #[test]
  fn a_transfer_result_is_tagged_and_flat() {
    let done = serde_json::to_value(TransferResult::Done(TransferReport {
      outcome: TransferOutcome {
        files: 1,
        skipped: 0,
        bytes: Some(15),
        elapsed: None,
        detail: String::new(),
      },
      storage_note: None,
    }))
    .expect("encode");
    assert_eq!(done["status"], serde_json::json!("done"));
    assert_eq!(done["files"], serde_json::json!(1));
    let exists = serde_json::to_value(TransferResult::Exists {
      path: "/sdcard/a".to_string(),
    })
    .expect("encode");
    assert_eq!(
      exists,
      serde_json::json!({"status": "exists", "path": "/sdcard/a"})
    );
    assert_eq!(
      serde_json::to_value(TransferResult::Stopped).expect("encode"),
      serde_json::json!({"status": "stopped"})
    );
  }

  /// The frontend sends these straight through, so a partial object has to
  /// deserialise and the tags have to be the ones `src/types/apps.ts` declares.
  #[test]
  fn the_sync_options_wire_shape_matches_the_typescript() {
    let options: SyncOptions =
      serde_json::from_str(r#"{"compare":"checksum","delete_extraneous":true}"#).expect("parse");
    assert_eq!(options.compare, files::SyncCompare::Checksum);
    assert!(options.delete_extraneous);
    assert!(!options.allow_case_collisions);
    let empty: SyncOptions = serde_json::from_str("{}").expect("parse");
    assert_eq!(empty, SyncOptions::default());
    assert_eq!(empty.compare, files::SyncCompare::SizeAndTime);
    assert_eq!(
      serde_json::to_value(files::SyncCompare::SizeAndTime).expect("encode"),
      serde_json::json!("size_and_time")
    );
  }

  #[test]
  fn the_install_progress_phases_are_the_ones_the_typescript_union_lists() {
    let phases: Vec<String> = ["resolving", "checking", "uploading", "done", "failed"]
      .iter()
      .map(|p| p.to_string())
      .collect();
    for phase in &phases {
      let value = serde_json::to_value(InstallProgress {
        device_id: "a".to_string(),
        device_name: "b".to_string(),
        phase: phase.clone(),
        message: "m".to_string(),
        done: 1,
        total: 2,
      })
      .expect("encode");
      assert_eq!(value["phase"], serde_json::json!(phase));
    }
    assert_eq!(EVENT_INSTALL_PROGRESS, "app-install-progress");
    assert_eq!(EVENT_SYNC_PROGRESS, "folder-sync-progress");
  }

  #[test]
  fn the_fleet_concurrency_is_clamped_at_both_ends() {
    for (asked, expected) in [
      (Some(0usize), 1usize),
      (Some(1), 1),
      (Some(4), 4),
      (Some(1000), MAX_FLEET_CONCURRENCY),
      (None, DEFAULT_FLEET_CONCURRENCY),
    ] {
      let limit = asked
        .unwrap_or(DEFAULT_FLEET_CONCURRENCY)
        .clamp(1, MAX_FLEET_CONCURRENCY);
      assert_eq!(limit, expected, "asked for {asked:?}");
    }
  }

  /// Two `pm install` sessions racing on one device is a real hazard, and a UI
  /// that sends an id twice never meant "install it twice".
  #[test]
  fn duplicate_device_ids_are_dropped_keeping_the_callers_order() {
    let ids = vec!["b", "a", "b", "c", "a"]
      .into_iter()
      .map(str::to_string)
      .collect();
    assert_eq!(dedupe(ids), vec!["b", "a", "c"]);
    assert!(dedupe(Vec::new()).is_empty());
  }

  /// A device that is gone must produce one failed row that names the problem,
  /// not an error that abandons the whole fleet install.
  #[test]
  fn a_failed_device_row_carries_the_reason_and_counts_as_a_failure() {
    let outcome = failed_outcome(
      "abc",
      "My Pixel",
      Some("com.a".to_string()),
      "emulator-5554 is now running other_avd, not mine.".to_string(),
      12,
    );
    assert!(!outcome.success);
    assert_eq!(outcome.installed_parts, 0);
    assert!(outcome.diagnosis.summary.contains("other_avd"));
    assert_eq!(outcome.diagnosis.i18n_key, "apps.install.errors.host");
    assert_eq!(outcome.device_name, "My Pixel");
  }

  fn prepared(entries: &[(&str, Option<&str>)]) -> Prepared {
    let apks: Vec<PathBuf> = entries
      .iter()
      .map(|(path, _)| PathBuf::from(path))
      .collect();
    let manifests: Vec<Option<ApkManifest>> = entries
      .iter()
      .map(|(_, split)| {
        Some(ApkManifest {
          package: Some("com.a".to_string()),
          split: split.map(str::to_string),
          ..ApkManifest::default()
        })
      })
      .collect();
    let base = manifests.iter().flatten().find(|m| !m.is_split()).cloned();
    Prepared {
      apks,
      manifests,
      base,
      warnings: Vec::new(),
      _staging: None,
    }
  }

  #[test]
  fn a_plain_apk_is_never_filtered() {
    let prepared = prepared(&[("/t/app.apk", None)]);
    let profile = DeviceProfile {
      abis: vec!["arm64-v8a".to_string()],
      sdk: Some(36),
    };
    let (apks, skipped) = choose_for_device(&prepared, &profile.abis).expect("chooses");
    assert_eq!(apks, vec![PathBuf::from("/t/app.apk")]);
    assert!(skipped.is_empty());
  }

  /// The saving this makes: without it, the x86 split is uploaded and the
  /// device answers INSTALL_FAILED_NO_MATCHING_ABIS after the transfer.
  #[test]
  fn a_split_set_drops_the_splits_this_device_cannot_use() {
    let prepared = prepared(&[
      ("/t/base.apk", None),
      ("/t/arm.apk", Some("config.arm64_v8a")),
      ("/t/x86.apk", Some("config.x86_64")),
      ("/t/dpi.apk", Some("config.xxhdpi")),
    ]);
    let profile = DeviceProfile {
      abis: vec!["arm64-v8a".to_string()],
      sdk: Some(36),
    };
    let (apks, skipped) = choose_for_device(&prepared, &profile.abis).expect("chooses");
    assert_eq!(
      apks,
      vec![
        PathBuf::from("/t/base.apk"),
        PathBuf::from("/t/arm.apk"),
        PathBuf::from("/t/dpi.apk")
      ]
    );
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].path, "/t/x86.apk");
  }

  /// Without aapt2 there is nothing to select on, so everything is sent and the
  /// device decides — which is what would have happened anyway. Guessing would
  /// be worse than not filtering.
  #[test]
  fn a_bundle_whose_manifests_could_not_be_read_is_sent_whole() {
    let mut prepared = prepared(&[("/t/base.apk", None), ("/t/x86.apk", Some("config.x86_64"))]);
    prepared.manifests[1] = None;
    let profile = DeviceProfile {
      abis: vec!["arm64-v8a".to_string()],
      sdk: Some(36),
    };
    let (apks, skipped) = choose_for_device(&prepared, &profile.abis).expect("chooses");
    assert_eq!(apks.len(), 2, "nothing is dropped on a guess");
    assert!(skipped.is_empty());
  }

  /// A device whose ABI list could not be read must get **everything**.
  ///
  /// Filtering against an empty list would drop every config split and install
  /// an app with no native library — a runtime `UnsatisfiedLinkError` with
  /// nothing in the install output to explain it. Verified live that Android
  /// accepts config splits for several ABIs in one session, so sending them all
  /// is safe.
  #[test]
  fn an_unknown_device_architecture_sends_every_split_rather_than_none() {
    let prepared = prepared(&[
      ("/t/base.apk", None),
      ("/t/arm.apk", Some("config.arm64_v8a")),
      ("/t/x86.apk", Some("config.x86_64")),
    ]);
    let (apks, skipped) =
      choose_for_device(&prepared, &DeviceProfile::default().abis).expect("chooses");
    assert_eq!(apks.len(), 3, "nothing may be dropped on a guess");
    assert!(skipped.is_empty());
  }

  #[test]
  fn a_staging_directory_removes_itself() {
    let staging = Staging::create().expect("staging");
    let path = staging.path.clone();
    assert!(path.is_dir());
    std::fs::write(path.join("a.apk"), b"x").expect("write");
    drop(staging);
    assert!(
      !path.exists(),
      "the extracted splits must not outlive the install"
    );
  }

  /// `inspect` has to refuse a file that is not an APK by name, before it opens
  /// anything.
  #[tokio::test]
  async fn inspecting_something_that_is_not_an_apk_says_so() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("notes.txt");
    std::fs::write(&path, b"hello").expect("write");
    let inspection = inspect(&path).await.expect("inspected");
    assert!(!inspection.installable);
    assert_eq!(inspection.kind, ContainerKind::Unsupported);
    assert!(
      inspection.warnings.iter().any(|w| w.contains("notes.txt")),
      "{:?}",
      inspection.warnings
    );
  }

  #[tokio::test]
  async fn inspecting_a_folder_is_refused_rather_than_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let error = inspect(dir.path()).await.expect_err("a folder");
    assert!(error.to_string().contains("folder"), "{error}");
  }

  #[tokio::test]
  async fn inspecting_a_zip_with_no_apks_reports_the_apkm_possibility() {
    use std::io::Write;
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("thing.apkm");
    {
      let file = std::fs::File::create(&path).expect("create");
      let mut writer = zip::ZipWriter::new(file);
      let options: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default();
      writer.start_file("info.json", options).expect("start");
      writer.write_all(b"{}").expect("write");
      writer.finish().expect("finish");
    }
    let inspection = inspect(&path).await.expect("inspected");
    assert!(!inspection.installable);
    assert!(
      inspection.warnings.iter().any(|w| w.contains("encrypted")),
      "{:?}",
      inspection.warnings
    );
  }

  #[tokio::test]
  async fn preparing_a_container_with_no_apk_is_refused_by_name() {
    use std::io::Write;
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("empty.apks");
    {
      let file = std::fs::File::create(&path).expect("create");
      let mut writer = zip::ZipWriter::new(file);
      let options: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default();
      writer.start_file("toc.pb", options).expect("start");
      writer.write_all(b"x").expect("write");
      writer.finish().expect("finish");
    }
    let error = prepare(std::slice::from_ref(&path))
      .await
      .expect_err("no apks");
    assert!(error.to_string().contains("empty.apks"), "{error}");
    assert!(error.to_string().contains("no APK"), "{error}");
  }

  #[tokio::test]
  async fn preparing_something_with_the_wrong_extension_is_refused_before_anything_is_opened() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("thing.tar.gz");
    std::fs::write(&path, b"not a zip").expect("write");
    let error = prepare(std::slice::from_ref(&path))
      .await
      .expect_err("wrong kind");
    assert!(error.to_string().contains("thing.tar.gz"), "{error}");
  }

  /// The bundle plan is what decides what gets extracted, so the command layer
  /// has to agree with it on the shape verified live.
  #[test]
  fn the_command_layer_plans_the_verified_bundle_the_same_way() {
    let plan = apk::plan_bundle(&[
      BundleEntry {
        name: "toc.pb".to_string(),
        uncompressed_size: 19,
        is_dir: false,
      },
      BundleEntry {
        name: "splits/base-master.apk".to_string(),
        uncompressed_size: 8538,
        is_dir: false,
      },
      BundleEntry {
        name: "splits/base-arm64_v8a.apk".to_string(),
        uncompressed_size: 25021,
        is_dir: false,
      },
    ]);
    assert_eq!(plan.apks.len(), 2);
    assert_eq!(plan.apks[0], "splits/base-master.apk");
  }
}
