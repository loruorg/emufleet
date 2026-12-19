//! The host side of an install: unpack a container, pick the APKs, send them.
//!
//! This is the crate's **one** install pipeline. It used to live inside
//! `commands/apps.rs`, where `fleet::batch` could not reach it, so a batch
//! install ran `adb install` on a bare path instead — which meant "Install" and
//! "Install across the fleet" understood different file formats. A `.apks`
//! bundle worked from one and failed from the other, and the split selection
//! that makes a bundle installable at all existed in only one of them.
//!
//! Two entry points:
//!
//! - [`prepare`] does the host-side work once: classify the container, extract
//!   what is inside it, read every manifest. Its result is shared across a
//!   whole fleet install rather than repeated per device.
//! - [`run_install`] sends a prepared set to one device, choosing `install` or
//!   `install-multiple` by how many APKs there are.
//!
//! [`install_source`] is the two together, for a caller that has a path and one
//! device and wants neither the progress events nor the per-device diagnosis
//! that `commands::apps` layers on top.

use super::AppsError;
use super::apk::{
  self, ApkManifest, ContainerKind, ManifestReader, MissingAbiSplit, SkippedSplit, SplitCandidate,
};
use crate::adb::install::InstallOptions;
use crate::adb::parse::InstallResult;
use crate::adb::serial::Serial;
use crate::adb::{Adb, TRANSFER_TIMEOUT};
use crate::paths;
use std::path::{Path, PathBuf};
use std::sync::Once;

/// A staging directory that removes itself.
///
/// `tempfile` is a dev-dependency, so this is the production equivalent: a
/// directory under EmuFleet's own cache root, deleted on drop. Kept as a guard
/// rather than a bare path so an early return in the middle of an install
/// cannot leak a few hundred megabytes of extracted splits.
#[derive(Debug)]
pub struct Staging {
  pub path: PathBuf,
}

fn staging_root() -> PathBuf {
  paths::cache_dir().join("apk-staging")
}

/// Remove the staging folders an earlier run left behind.
///
/// [`Staging`] removes its folder on drop, but a crash or a kill skips the
/// drop, and one bundle can leave several gigabytes. Runs once per process,
/// before this process makes its first folder, so it never removes a folder
/// that is in use. The app calls it at start; [`Staging::create`] calls it
/// too, so an install that starts first waits for it.
pub fn sweep_stale_staging() {
  static SWEPT: Once = Once::new();
  SWEPT.call_once(|| sweep(&staging_root()));
}

/// Remove every folder under `root`.
fn sweep(root: &Path) {
  let Ok(entries) = std::fs::read_dir(root) else {
    return;
  };
  for entry in entries.flatten() {
    let path = entry.path();
    if let Err(e) = std::fs::remove_dir_all(&path) {
      log::warn!("could not remove stale APK staging {}: {e}", path.display());
    }
  }
}

impl Staging {
  pub fn create() -> Result<Self, AppsError> {
    // Not in tests: they share the real cache root with a running app, whose
    // install must keep its folder.
    #[cfg(not(test))]
    sweep_stale_staging();
    let path = staging_root().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&path)
      .map_err(|e| AppsError::Io(format!("Cannot create {}: {e}", path.display())))?;
    Ok(Self { path })
  }
}

impl Drop for Staging {
  fn drop(&mut self) {
    let _ = std::fs::remove_dir_all(&self.path);
  }
}

/// Read every APK's manifest without parking a tokio worker.
///
/// `aapt2` is a process with a 45-second deadline; running it inline from an
/// `async fn` blocks the runtime for its whole duration, which is the same
/// mistake as a non-async command. The whole batch goes to one blocking worker.
pub async fn read_manifests(
  reader: &Option<ManifestReader>,
  apks: &[PathBuf],
) -> Vec<Result<ApkManifest, String>> {
  apk::read_manifests_async(reader.clone(), apks.to_vec()).await
}

/// [`apk::list_bundle`] off the runtime: opening a ZIP reads its whole central
/// directory from disk.
pub async fn list_bundle_async(source: &Path) -> Result<Vec<apk::BundleEntry>, AppsError> {
  let path = source.to_path_buf();
  let display = source.display().to_string();
  tauri::async_runtime::spawn_blocking(move || apk::list_bundle(&path))
    .await
    .unwrap_or_else(|_| Err("Reading the bundle was cancelled.".to_string()))
    .map_err(|reason| AppsError::Apk {
      path: display,
      reason,
    })
}

/// [`apk::extract_entries`] off the runtime: a split set is hundreds of
/// megabytes of inflate and disk write.
pub async fn extract_entries_async(
  source: &Path,
  wanted: Vec<String>,
  dest: PathBuf,
) -> Result<Vec<PathBuf>, AppsError> {
  let path = source.to_path_buf();
  let display = source.display().to_string();
  tauri::async_runtime::spawn_blocking(move || apk::extract_entries(&path, &wanted, &dest))
    .await
    .unwrap_or_else(|_| Err("Unpacking the bundle was cancelled.".to_string()))
    .map_err(|reason| AppsError::Apk {
      path: display,
      reason,
    })
}

// ---------------------------------------------------------------------------
// install
// ---------------------------------------------------------------------------

/// The host-side half of an install, done once and shared by every device.
#[derive(Debug)]
pub struct Prepared {
  /// Absolute paths to every APK to consider, base first.
  pub apks: Vec<PathBuf>,
  pub manifests: Vec<Option<ApkManifest>>,
  pub base: Option<ApkManifest>,
  pub warnings: Vec<String>,
  /// Kept alive so the extracted splits survive until every device is done.
  pub _staging: Option<Staging>,
}

/// Prepare one file, or several plain APKs of one app as a split set.
pub async fn prepare(sources: &[PathBuf]) -> Result<Prepared, AppsError> {
  match sources {
    [] => Err(AppsError::Rejected(
      "No file to install was given.".to_string(),
    )),
    [one] => prepare_one(one).await,
    many => prepare_loose_set(many).await,
  }
}

/// Several plain APKs that together make one app: a base and its splits.
///
/// The set is refused when one of the files is a bundle (a bundle carries its
/// own splits), when no file is a base, or when the files belong to more than
/// one app. [`crate::apps::sources::group_sources`] splits a drop into such
/// sets first.
async fn prepare_loose_set(sources: &[PathBuf]) -> Result<Prepared, AppsError> {
  for source in sources {
    let file_name = source
      .file_name()
      .map(|n| n.to_string_lossy().into_owned())
      .unwrap_or_default();
    if apk::classify_container(&file_name) != ContainerKind::Apk {
      return Err(AppsError::Rejected(format!(
        "{file_name} is not a plain APK. Install a bundle on its own, not with other files."
      )));
    }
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
  }
  let sdk = crate::sdk::detect_sdk();
  let reader = sdk.as_deref().and_then(apk::find_manifest_reader);
  let manifests: Vec<Option<ApkManifest>> = read_manifests(&reader, sources)
    .await
    .into_iter()
    .map(Result::ok)
    .collect();
  let mut warnings = Vec::new();
  if reader.is_none() {
    warnings.push(
      "This SDK has no build-tools, so aapt2 could not check that these APKs belong together. \
       Every APK will be sent, and the device will reject any that do not fit."
        .to_string(),
    );
  }
  let packages: Vec<String> = {
    let mut found: Vec<String> = manifests
      .iter()
      .flatten()
      .filter_map(|manifest| manifest.package.clone())
      .collect();
    found.sort();
    found.dedup();
    found
  };
  if packages.len() > 1 {
    return Err(AppsError::Rejected(format!(
      "These APKs belong to different apps ({}). Install each app on its own.",
      packages.join(", ")
    )));
  }
  let base = manifests
    .iter()
    .flatten()
    .find(|manifest| !manifest.is_split())
    .cloned();
  if reader.is_some() && base.is_none() {
    return Err(AppsError::Rejected(
      "None of these APKs is a base APK: each one declares a split name. Add the base APK to the \
       set."
        .to_string(),
    ));
  }
  // Base first, so `install-multiple` and the selection both see it first.
  let mut paired: Vec<(PathBuf, Option<ApkManifest>)> =
    sources.iter().cloned().zip(manifests).collect();
  paired.sort_by_key(|(_, manifest)| manifest.as_ref().is_some_and(ApkManifest::is_split));
  let (apks, manifests) = paired.into_iter().unzip();
  Ok(Prepared {
    apks,
    manifests,
    base,
    warnings,
    _staging: None,
  })
}

async fn prepare_one(source: &Path) -> Result<Prepared, AppsError> {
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
  if kind == ContainerKind::Unsupported {
    return Err(AppsError::Rejected(format!(
      "{file_name} is not an APK or an APK bundle. EmuFleet installs .apk files and .apks, .xapk, \
       .apkm and .zip containers of them."
    )));
  }
  let sdk = crate::sdk::detect_sdk();
  let reader = sdk.as_deref().and_then(apk::find_manifest_reader);
  let mut warnings = Vec::new();

  if !kind.is_bundle() {
    let manifest = read_manifests(&reader, &[source.to_path_buf()])
      .await
      .pop()
      .and_then(Result::ok);
    if manifest.is_none() {
      warnings.push(
        "This SDK has no build-tools, so the APK's ABI and minimum SDK could not be checked before \
         installing. A mismatch will show up as an INSTALL_FAILED code from the device instead."
          .to_string(),
      );
    }
    return Ok(Prepared {
      apks: vec![source.to_path_buf()],
      manifests: vec![manifest.clone()],
      base: manifest,
      warnings,
      _staging: None,
    });
  }

  let entries = list_bundle_async(source).await?;
  let plan = apk::plan_bundle(&entries);
  if plan.apks.is_empty() {
    return Err(AppsError::Apk {
      path: source.display().to_string(),
      reason: "is a ZIP archive but holds no APK. An encrypted .apkm cannot be read.".to_string(),
    });
  }
  if !plan.obb.is_empty() {
    warnings.push(format!(
      "{} OBB expansion file(s) in this bundle were not installed. Push them to \
       /sdcard/Android/obb/<package>/ if the app needs them.",
      plan.obb.len()
    ));
  }
  let staging = Staging::create()?;
  let extracted = extract_entries_async(source, plan.apks.clone(), staging.path.clone()).await?;
  let manifests: Vec<Option<ApkManifest>> = read_manifests(&reader, &extracted)
    .await
    .into_iter()
    .map(Result::ok)
    .collect();
  let base = manifests
    .iter()
    .flatten()
    .find(|manifest| !manifest.is_split())
    .cloned();
  if reader.is_none() {
    warnings.push(
      "This SDK has no build-tools, so aapt2 could not say which APKs in this bundle belong to \
       this device. Every APK in it will be sent, and the device will reject any that do not fit."
        .to_string(),
    );
  } else if base.is_none() {
    return Err(AppsError::Apk {
      path: source.display().to_string(),
      reason: "holds no base APK — every APK in it declares a split= name, and a split set \
               cannot be installed without its base."
        .to_string(),
    });
  }
  Ok(Prepared {
    apks: extracted,
    manifests,
    base,
    warnings,
    _staging: Some(staging),
  })
}
pub async fn run_install(
  adb: &Adb,
  serial: &Serial,
  apks: &[PathBuf],
  options: &InstallOptions,
) -> Result<InstallResult, AppsError> {
  if apks.len() == 1 {
    // Plain `install`: its failure messages name the file, `install-multiple`'s
    // do not.
    return Ok(crate::adb::install::install(adb, serial, &apks[0], options).await?);
  }
  let paths: Vec<String> = apks
    .iter()
    .map(|p| p.to_string_lossy().into_owned())
    .collect();
  let args = apk::install_multiple_args(options, &paths);
  let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
  let captured = adb.run(serial, &borrowed, TRANSFER_TIMEOUT).await?;
  let text = captured.combined_text();
  let mut result = crate::adb::parse::parse_install_result(&text);
  if result.success && !captured.success() {
    result.success = false;
    result.message = "adb printed Success but exited non-zero.".to_string();
  }
  Ok(result)
}

/// Prepare a source and install it on one device, in one call.
///
/// For a caller that has a path and a device and wants neither the progress
/// events nor the per-device diagnosis `commands::apps` layers on top —
/// `fleet::batch`, in practice. It handles `.apks`, `.xapk`, `.apkm` and `.zip`
/// containers and picks the right splits, exactly as the single-device command
/// does, because it is the same code.
pub async fn install_source(
  adb: &Adb,
  serial: &Serial,
  source: &Path,
  options: &InstallOptions,
  device_abis: &[String],
) -> Result<InstallResult, AppsError> {
  let prepared = prepare(&[source.to_path_buf()]).await?;
  let (apks, _skipped) = choose_for_device(&prepared, device_abis)
    .map_err(|refusal| AppsError::Rejected(refusal.to_string()))?;
  run_install(adb, serial, &apks, options).await
}

/// Which of the prepared APKs this device gets.
///
/// Three cases send everything untouched, and each is a deliberate refusal to
/// guess:
///
/// - a single APK, where there is nothing to choose;
/// - a bundle whose base could not be identified;
/// - **a device whose ABI list could not be read.** Filtering on an empty ABI
///   list would drop every config split and install an app with no native
///   library, which crashes at runtime with an `UnsatisfiedLinkError` and gives
///   the user nothing to go on. Sending them all is safe: verified live on this
///   machine that `install-multiple base.apk split_config.arm64_v8a.apk
///   split_config.x86_64.apk` succeeds and `pm path` lists all three, so
///   Android accepts config splits for several ABIs in one session.
///
/// A set whose ABI splits are all for other architectures is refused with
/// [`MissingAbiSplit`]: installed without them, the app stops at launch.
pub fn choose_for_device(
  prepared: &Prepared,
  device_abis: &[String],
) -> Result<(Vec<PathBuf>, Vec<SkippedSplit>), MissingAbiSplit> {
  if prepared.apks.len() < 2 || prepared.base.is_none() || device_abis.is_empty() {
    return Ok((prepared.apks.clone(), Vec::new()));
  }
  let candidates: Vec<SplitCandidate> = prepared
    .apks
    .iter()
    .zip(prepared.manifests.iter())
    .filter_map(|(path, manifest)| {
      manifest.as_ref().map(|manifest| SplitCandidate {
        path: path.clone(),
        manifest: manifest.clone(),
      })
    })
    .collect();
  if candidates.len() != prepared.apks.len() {
    // A manifest could not be read for at least one APK, so selection would be
    // guessing. Send them all and let the device decide, which is what would
    // have happened without aapt2 anyway.
    return Ok((prepared.apks.clone(), Vec::new()));
  }
  let selection = apk::select_splits(&candidates, device_abis)?;
  Ok((
    selection.install.iter().map(PathBuf::from).collect(),
    selection.skipped,
  ))
}

#[cfg(test)]
mod tests {
  use super::*;

  /// A crash skips the drop that removes a staging folder. The next start
  /// must remove what is left.
  #[test]
  fn a_sweep_removes_every_folder_left_behind() {
    let root = tempfile::tempdir().expect("tempdir");
    let left = root.path().join("a1b2");
    std::fs::create_dir_all(left.join("nested")).expect("mkdir");
    std::fs::write(left.join("nested/base.apk"), b"x").expect("write");
    sweep(root.path());
    assert!(!left.exists());
    assert!(root.path().exists(), "the root itself stays");
  }
}
