//! SDK detection, bootstrap, licence, and system-image commands.

use crate::config::ConfigStore;
use crate::device::DeviceStore;
use crate::sdk::cache::{self, Interrupted};
use crate::sdk::detect::SdkReadiness;
use crate::sdk::licenses::{self, License, LicenseStatus};
use crate::sdk::manager::{ImageDependent, ImageListing, MissingImage, SystemImage, ToolStatus};
use crate::sdk::repository::{HostArch, HostOs, HostSupport, offline_host_support};
use crate::sdk::{self, bootstrap, installer, manager, slots, unpack};
use std::path::PathBuf;
use tauri::{AppHandle, State};

#[derive(serde::Serialize)]
pub struct SdkStatus {
  pub sdk_path: Option<String>,
  /// Kept for wire compatibility; identical to `ready`.
  pub has_tools: bool,
  pub has_emulator: bool,
  pub has_adb: bool,
  /// The single definition of "usable": emulator and adb both present.
  pub ready: bool,
  /// Components still missing, empty when ready.
  pub missing: Vec<String>,
  /// The managed path even when the SDK is incomplete, so the UI can show
  /// where a bootstrap will land.
  pub managed_path: String,
}

#[tauri::command]
pub fn detect_sdk_cmd() -> Option<String> {
  sdk::detect_sdk().map(|p| p.to_string_lossy().to_string())
}

#[tauri::command]
pub fn sdk_status() -> SdkStatus {
  let (managed_path, readiness): (PathBuf, SdkReadiness) = sdk::detect::managed_sdk_readiness();
  let ready = readiness.is_ready();
  SdkStatus {
    // `sdk_path` stays "the usable SDK", so it is None until the SDK is
    // actually usable. `managed_path` always carries the location.
    sdk_path: ready.then(|| managed_path.to_string_lossy().to_string()),
    has_tools: ready,
    has_emulator: readiness.has_emulator,
    has_adb: readiness.has_adb,
    ready,
    missing: readiness
      .missing()
      .into_iter()
      .map(str::to_string)
      .collect(),
    managed_path: managed_path.to_string_lossy().to_string(),
  }
}

/// Report whether Google publishes the archives this host needs, before any
/// bootstrap spends bandwidth on a download that cannot run here.
#[tauri::command]
pub async fn sdk_host_support_cmd() -> Result<HostSupport, String> {
  bootstrap::preflight_host().await
}

/// The host verdict computed without a network round trip, from what we already
/// know about the published archives. Safe to call on startup.
#[tauri::command]
pub fn sdk_host_support_offline_cmd() -> HostSupport {
  offline_host_support(HostOs::current(), HostArch::current())
}

#[tauri::command]
pub async fn bootstrap_sdk_cmd(
  app: AppHandle,
  config: State<'_, ConfigStore>,
) -> Result<String, String> {
  let path = bootstrap::bootstrap_sdk(&app).await?;
  let s = path.to_string_lossy().to_string();
  config.set_sdk_path(Some(s.clone()));
  Ok(s)
}

/// Pre-flight: the list of package ids the bootstrap will install. Lets the
/// frontend render a placeholder row for each before any bytes arrive.
#[tauri::command]
pub fn bootstrap_packages_cmd() -> Vec<String> {
  bootstrap::bootstrap_packages_to_install()
}

/// Cancel every in-flight bootstrap download. Returns how many were stopped.
#[tauri::command]
pub fn cancel_bootstrap_cmd() -> usize {
  bootstrap::cancel_bootstrap()
}

#[tauri::command]
pub async fn list_available_images_cmd(sdk_path: String) -> Result<Vec<SystemImage>, String> {
  sdk::list_available_images(&sdk::detect::managed_sdk_for(&sdk_path)).await
}

#[tauri::command]
pub async fn list_installed_images_cmd(sdk_path: String) -> Result<Vec<SystemImage>, String> {
  manager::list_installed_images_async(&sdk::detect::managed_sdk_for(&sdk_path)).await
}

#[tauri::command]
pub async fn list_all_images_cmd(sdk_path: String) -> Result<Vec<SystemImage>, String> {
  sdk::list_all_images(&sdk::detect::managed_sdk_for(&sdk_path)).await
}

/// The image list plus whether the repository could be reached.
///
/// Prefer this over `list_all_images_cmd`: it is the only variant that lets the
/// UI tell "there are no images" apart from "we could not ask".
#[tauri::command]
pub async fn list_images_detailed_cmd(sdk_path: String) -> Result<ImageListing, String> {
  manager::list_all_images_detailed(&sdk::detect::managed_sdk_for(&sdk_path)).await
}

/// Install one package: a system image, the emulator or the platform tools.
/// Its licence must be accepted. The emulator and the platform tools are not
/// replaced while a device runs on them.
#[tauri::command]
pub async fn install_package_cmd(
  app: AppHandle,
  devices: State<'_, DeviceStore>,
  sdk_path: String,
  package: String,
) -> Result<(), String> {
  if manager::TOOL_PACKAGES.contains(&package.as_str())
    && devices
      .list()
      .iter()
      .any(|device| device.status.is_active())
  {
    return Err(format!(
      "Stop every device before you update {package}. Running devices use it."
    ));
  }
  sdk::install_package(&app, &sdk::detect::managed_sdk_for(&sdk_path), &package).await
}

/// Cancel an in-flight package install and drop its partial download. `false`
/// when nothing is running for it.
#[tauri::command]
pub fn cancel_install_cmd(package: String) -> bool {
  installer::cancel_install(&package)
}

/// Stop an in-flight install and keep its partial download, so a later install
/// continues from it. `false` when nothing is running for it.
#[tauri::command]
pub fn pause_install_cmd(package: String) -> bool {
  installer::pause_install(&package)
}

/// Drop the kept bytes of a paused download. Nothing runs for it, so there is
/// nothing to cancel.
#[tauri::command]
pub async fn clear_paused_download_cmd(package: String) -> Result<(), String> {
  if installer::installs_in_flight().contains(&package) {
    return Err(format!("{package} is downloading. Cancel it instead."));
  }
  tauri::async_runtime::spawn_blocking(move || {
    cache::forget_package(&crate::paths::sdk_archive_cache_dir(), &package);
  })
  .await
  .map_err(|e| format!("cache task: {e}"))
}

/// Downloads a quit, a crash or a pause stopped. Call at launch: it also
/// clears what a killed unpack left in the SDK. The caller continues the ones
/// that are not paused.
#[tauri::command]
pub async fn interrupted_installs_cmd() -> Result<Vec<Interrupted>, String> {
  tauri::async_runtime::spawn_blocking(|| {
    unpack::sweep(&crate::paths::sdk_dir());
    cache::interrupted(
      &crate::paths::sdk_archive_cache_dir(),
      &installer::installs_in_flight(),
    )
  })
  .await
  .map_err(|e| format!("download scan task: {e}"))
}

/// Bytes in the download cache that no running install uses.
#[tauri::command]
pub async fn download_cache_size_cmd() -> Result<u64, String> {
  tauri::async_runtime::spawn_blocking(|| {
    cache::size(
      &crate::paths::sdk_archive_cache_dir(),
      &installer::installs_in_flight(),
    )
  })
  .await
  .map_err(|e| format!("cache scan task: {e}"))
}

/// Remove every cached download that no running install uses, paused ones
/// included. Returns the bytes removed.
#[tauri::command]
pub async fn clear_download_cache_cmd() -> Result<u64, String> {
  tauri::async_runtime::spawn_blocking(|| {
    cache::clear(
      &crate::paths::sdk_archive_cache_dir(),
      &installer::installs_in_flight(),
    )
  })
  .await
  .map_err(|e| format!("cache clear task: {e}"))?
}

/// How many installs may run at once: the "Downloads at once" preference.
/// Returns the limit applied.
#[tauri::command]
pub fn set_install_limit_cmd(limit: usize) -> usize {
  slots::install_slots().set_limit(limit)
}

/// The emulator and the platform tools, with their update state.
#[tauri::command]
pub async fn list_tools_cmd(sdk_path: String) -> Result<Vec<ToolStatus>, String> {
  manager::list_tools(&sdk::detect::managed_sdk_for(&sdk_path)).await
}

/// Install a system image from a zip on this computer. Returns its package.
#[tauri::command]
pub async fn install_local_image_cmd(
  app: AppHandle,
  sdk_path: String,
  path: String,
) -> Result<String, String> {
  sdk::local::install_local_image(
    Some(app),
    &sdk::detect::managed_sdk_for(&sdk_path),
    std::path::Path::new(&path),
  )
  .await
}

/// Devices whose system image is gone, with the image to download.
#[tauri::command]
pub async fn missing_device_images_cmd(
  devices: State<'_, DeviceStore>,
  sdk_path: String,
) -> Result<Vec<MissingImage>, String> {
  Ok(manager::missing_images(
    &devices,
    &sdk::detect::managed_sdk_for(&sdk_path),
  ))
}

/// Package paths currently installing.
#[tauri::command]
pub fn installs_in_flight_cmd() -> Vec<String> {
  installer::installs_in_flight()
}

/// Devices that would break if `package` were removed. Empty means the image is
/// safe to uninstall.
#[tauri::command]
pub fn image_dependents_cmd(
  devices: State<'_, DeviceStore>,
  package: String,
) -> Vec<ImageDependent> {
  manager::devices_using_image(&devices, &package)
}

/// Uninstall a system image, refusing while any device still references it.
///
/// `async`: removing an image is a recursive unlink of several gigabytes, and a
/// synchronous command body runs inline on the thread that dispatches IPC.
#[tauri::command]
pub async fn uninstall_system_image_cmd(
  devices: State<'_, DeviceStore>,
  sdk_path: String,
  package: String,
) -> Result<(), String> {
  // The dependency check needs the store, so it stays here; it is one lock and
  // a filter. Only the unlink moves off the thread.
  manager::refuse_uninstall_while_in_use(&devices, &package)?;
  remove_image(sdk_path, package).await
}

/// Uninstall an image even though devices depend on it. Only call this after
/// showing the user the list from `image_dependents_cmd` and having them
/// confirm.
#[tauri::command]
pub async fn force_uninstall_system_image_cmd(
  sdk_path: String,
  package: String,
) -> Result<(), String> {
  remove_image(sdk_path, package).await
}

async fn remove_image(sdk_path: String, package: String) -> Result<(), String> {
  tauri::async_runtime::spawn_blocking(move || {
    manager::force_uninstall_system_image(&sdk::detect::managed_sdk_for(&sdk_path), &package)
  })
  .await
  .map_err(|e| format!("uninstall task: {e}"))?
}

// ---------------------------------------------------------------------------
// Licences
// ---------------------------------------------------------------------------

/// Every licence the repository declares, with its local acceptance state.
///
/// Without an accepted `<sdk>/licenses/<id>` file, Gradle and Android Studio
/// refuse to use this SDK at all, which is exactly what a "self-contained SDK"
/// must not do.
#[tauri::command]
pub async fn list_sdk_licenses_cmd(sdk_path: String) -> Result<Vec<LicenseStatus>, String> {
  let root = sdk::detect::managed_sdk_for(&sdk_path);
  let main = sdk::repository::fetch_main_manifest().await?;
  let catalog = sdk::repository::fetch_all_system_image_manifests().await;

  let mut uses = main.uses_license();
  uses.extend(catalog.uses_license());

  let mut licenses: Vec<License> = main.licenses;
  for license in catalog.licenses {
    if !licenses.iter().any(|l| l.id == license.id) {
      licenses.push(license);
    }
  }

  tokio::task::spawn_blocking(move || licenses::statuses(&root, &licenses, &uses))
    .await
    .map_err(|e| format!("licence scan task: {e}"))
    .inspect(|statuses| {
      if statuses.is_empty() {
        log::warn!("no licences parsed from the repository manifests");
      }
    })
}

/// Record acceptance of one licence, writing `<sdk>/licenses/<id>` in the exact
/// format the Android tooling reads: a newline followed by the SHA-1 of the
/// licence body, with previously accepted revisions preserved.
///
/// `text` must be the licence body exactly as `list_sdk_licenses_cmd` returned
/// it; the hash is over those bytes.
#[tauri::command]
pub fn accept_sdk_license_cmd(
  sdk_path: String,
  id: String,
  license_type: String,
  text: String,
) -> Result<String, String> {
  let license = License {
    id,
    license_type,
    text,
  };
  licenses::accept(&sdk::detect::managed_sdk_for(&sdk_path), &license)?;
  Ok(license.hash())
}

/// Drop the acceptance record for one licence.
#[tauri::command]
pub fn revoke_sdk_license_cmd(sdk_path: String, id: String) -> Result<(), String> {
  licenses::revoke(&sdk::detect::managed_sdk_for(&sdk_path), &id)
}

/// Hashes already recorded for one licence id.
#[tauri::command]
pub fn sdk_license_acceptances_cmd(sdk_path: String, id: String) -> Result<Vec<String>, String> {
  licenses::accepted_hashes(&sdk::detect::managed_sdk_for(&sdk_path), &id)
}
