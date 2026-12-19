//! System-image management: list installed (FS scan), list available (parsed
//! manifest), install + uninstall via native Rust. The legacy sdkmanager-based
//! implementation is gone; everything goes through `sdk::repository` and
//! `sdk::installer`.

use crate::device::{Device, DeviceStore};
use crate::sdk::api_level::ApiLevel;
use crate::sdk::installer::{self, InstalledMetadata};
use crate::sdk::licenses::{self, License};
use crate::sdk::repository::{
  HostArch, HostOs, Manifest, Package, Revision, SystemImageCatalog,
  fetch_all_system_image_manifests, fetch_main_manifest,
};
use crate::sdk::{tags, unpack};
use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::AppHandle;

/// A system image, installed or merely advertised.
#[derive(Debug, Clone, Serialize)]
pub struct SystemImage {
  /// Full-fidelity API level. Serialises as a JSON number for a plain integer
  /// level (`34`) and as a string for the richer forms (`"36.1"`,
  /// `"35-ext15"`, `"CANARY"`), so existing integer consumers keep working.
  pub api_level: ApiLevel,
  /// Numeric part of the API level, for callers that need a plain integer
  /// (device records, AVD config). `None` for a pure codename such as
  /// `android-CANARY`, which cannot be expressed as a number.
  pub api_major: Option<u16>,
  pub abi: String,
  pub tag: String,
  /// Pre-formatted package id (e.g. `system-images;android-34;google_apis;arm64-v8a`).
  pub package: String,
  pub display_name: String,
  pub installed: bool,
  /// Bytes on disk for installed images; advertised archive size otherwise.
  pub size_bytes: Option<u64>,
  /// Revision recorded in the installed `source.properties`, when present.
  pub installed_revision: Option<Revision>,
  /// Revision the manifest currently advertises.
  pub available_revision: Option<Revision>,
  /// True when both revisions are known and the advertised one is newer.
  pub update_available: bool,
  /// False when this image is listed but has no archive for this host.
  pub installable_here: bool,
  /// True for a beta or codename release (`37.2-beta1`, `CANARY`). These are
  /// now visible in the catalogue, so the UI needs to be able to mark them as
  /// preview rather than offering them as ordinary choices.
  pub preview: bool,
  /// The licence a download of this image needs accepted. `None` for an
  /// installed image or a package that names none.
  pub license_id: Option<String>,
}

/// A listing plus whatever went wrong producing it.
#[derive(Debug, Clone, Serialize)]
pub struct ImageListing {
  pub images: Vec<SystemImage>,
  /// Set when the repository could not be reached at all. The image list then
  /// holds only what is already installed, and the UI must say so rather than
  /// presenting an empty catalogue as the truth.
  pub repository_unreachable: bool,
  /// Human-readable description of any manifest that failed.
  pub warning: Option<String>,
}

fn package_id(api_level: &ApiLevel, tag: &str, abi: &str) -> String {
  format!("system-images;{};{tag};{abi}", api_level.dir_name())
}

fn is_system_image_dir(path: &Path) -> bool {
  path.join("system.img").exists() || path.join("kernel-ranchu").exists()
}

fn dir_size(path: &Path) -> std::io::Result<u64> {
  let mut total = 0u64;
  for entry in fs::read_dir(path)? {
    let entry = entry?;
    let metadata = entry.metadata()?;
    if metadata.is_dir() {
      total += dir_size(&entry.path())?;
    } else if metadata.is_file() {
      total += metadata.len();
    }
  }
  Ok(total)
}

fn sort_images(images: &mut [SystemImage]) {
  images.sort_by(|a, b| {
    b.api_level
      .cmp(&a.api_level)
      .then_with(|| a.abi.cmp(&b.abi))
      .then_with(|| a.tag.cmp(&b.tag))
  });
}

/// Identity of an image, independent of where it was listed from.
fn image_key(image: &SystemImage) -> (String, String, String) {
  (
    image.api_level.to_string(),
    image.tag.clone(),
    image.abi.clone(),
  )
}

/// Scan `<sdk>/system-images/android-{api}/{tag}/{abi}/` for installed system
/// images. An entry counts as installed when its dir contains `system.img` or
/// the QEMU ranchu kernel.
///
/// Blocking: walks every installed image to size it. Call
/// [`list_installed_images_async`] from async code.
pub fn list_installed_images(sdk_path: &Path) -> Result<Vec<SystemImage>, String> {
  let root = sdk_path.join("system-images");
  if !root.exists() {
    return Ok(Vec::new());
  }
  let mut out = Vec::new();
  for api_entry in fs::read_dir(&root).map_err(|e| format!("read system-images: {e}"))? {
    let api_entry = api_entry.map_err(|e| format!("read api entry: {e}"))?;
    let api_path = api_entry.path();
    if !api_path.is_dir() {
      continue;
    }
    let api_dir_name = api_entry.file_name();
    if unpack::is_hidden(&api_dir_name.to_string_lossy()) {
      continue;
    }
    // Parsed as an `ApiLevel`, so `android-36.1`, `android-35-ext15` and
    // `android-CANARY` stay visible after installation instead of being
    // silently dropped by a `u8` parse.
    let Some(api_level) = ApiLevel::from_dir_name(&api_dir_name.to_string_lossy()) else {
      continue;
    };
    for tag_entry in fs::read_dir(&api_path).map_err(|e| format!("read tag dir: {e}"))? {
      let tag_entry = tag_entry.map_err(|e| format!("read tag entry: {e}"))?;
      let tag_path = tag_entry.path();
      if !tag_path.is_dir() {
        continue;
      }
      let tag = tag_entry.file_name().to_string_lossy().into_owned();
      if unpack::is_hidden(&tag) {
        continue;
      }
      for abi_entry in fs::read_dir(&tag_path).map_err(|e| format!("read abi dir: {e}"))? {
        let abi_entry = abi_entry.map_err(|e| format!("read abi entry: {e}"))?;
        let abi_path = abi_entry.path();
        if !abi_path.is_dir() || !is_system_image_dir(&abi_path) {
          continue;
        }
        let abi = abi_entry.file_name().to_string_lossy().into_owned();
        // A staging or backup directory of an install has a `system.img`
        // too. It is not an image.
        if unpack::is_hidden(&abi) {
          continue;
        }
        let package = package_id(&api_level, &tag, &abi);
        let metadata: Option<InstalledMetadata> = installer::read_installed_metadata(&abi_path);
        out.push(SystemImage {
          api_major: api_level.major_u16(),
          preview: api_level.is_preview(),
          display_name: metadata
            .as_ref()
            .and_then(|m| m.description.clone())
            .unwrap_or_else(|| format!("Android API {api_level}")),
          installed_revision: metadata.as_ref().and_then(|m| m.revision),
          api_level: api_level.clone(),
          abi,
          tag: tag.clone(),
          package,
          installed: true,
          size_bytes: dir_size(&abi_path).ok(),
          available_revision: None,
          update_available: false,
          installable_here: true,
          license_id: None,
        });
      }
    }
  }
  sort_images(&mut out);
  Ok(out)
}

/// [`list_installed_images`] on the blocking pool. The scan sizes every
/// installed image, which means walking gigabytes of files; on a runtime worker
/// that stalls every concurrent download and all IPC.
pub async fn list_installed_images_async(sdk_path: &Path) -> Result<Vec<SystemImage>, String> {
  let path: PathBuf = sdk_path.to_path_buf();
  tokio::task::spawn_blocking(move || list_installed_images(&path))
    .await
    .map_err(|e| format!("image scan task: {e}"))?
}

/// Parse a `system-images;android-{api};{tag};{abi}` package path. Returns
/// `None` on malformed input.
pub(crate) fn parse_system_image_package(path: &str) -> Option<(ApiLevel, String, String)> {
  let parts: Vec<&str> = path.split(';').collect();
  if parts.len() != 4 || parts[0] != "system-images" {
    return None;
  }
  let api_level = ApiLevel::from_dir_name(parts[1])?;
  if parts[2].is_empty() || parts[3].is_empty() {
    return None;
  }
  Some((api_level, parts[2].to_string(), parts[3].to_string()))
}

fn package_to_system_image(pkg: &Package, os: HostOs, arch: HostArch) -> Option<SystemImage> {
  let (api_level, tag, abi) = parse_system_image_package(&pkg.path)?;
  let archive = pkg.archive_for_host(os, arch);
  Some(SystemImage {
    api_major: api_level.major_u16(),
    preview: api_level.is_preview(),
    api_level,
    abi,
    tag,
    package: pkg.path.clone(),
    display_name: pkg.display_name.clone(),
    installed: false,
    size_bytes: archive
      .map(|a| a.size)
      .or_else(|| pkg.archives.first().map(|a| a.size)),
    installed_revision: None,
    available_revision: Some(pkg.revision),
    update_available: false,
    installable_here: archive.is_some(),
    license_id: pkg.license_id.clone(),
  })
}

/// Merge the advertised catalogue into an installed list: mark updates, and
/// append everything not installed.
fn merge_catalog(
  installed: Vec<SystemImage>,
  packages: &[Package],
  os: HostOs,
  arch: HostArch,
) -> Vec<SystemImage> {
  let installed_keys: HashSet<(String, String, String)> = installed.iter().map(image_key).collect();
  let mut all = installed;

  for pkg in packages {
    let Some(image) = package_to_system_image(pkg, os, arch) else {
      continue;
    };
    let key = image_key(&image);
    if installed_keys.contains(&key) {
      // Same image, already on disk: carry the advertised revision across so
      // the UI can offer an update.
      if let Some(existing) = all.iter_mut().find(|i| image_key(i) == key) {
        existing.available_revision = image.available_revision;
        existing.update_available = match (existing.installed_revision, image.available_revision) {
          (Some(local), Some(remote)) => remote > local,
          // Without a recorded local revision there is nothing to compare, so
          // claiming an update would be a guess.
          _ => false,
        };
        if existing.display_name.starts_with("Android API ") && !image.display_name.is_empty() {
          existing.display_name = image.display_name;
        }
      }
      continue;
    }
    all.push(image);
  }
  sort_images(&mut all);
  all
}

/// Fetch every advertised system image across the known tags, excluding what is
/// already installed.
pub async fn list_available_images(sdk_path: &Path) -> Result<Vec<SystemImage>, String> {
  let installed = list_installed_images_async(sdk_path).await?;
  let installed_keys: HashSet<(String, String, String)> = installed.iter().map(image_key).collect();

  let catalog = fetch_all_system_image_manifests().await;
  if catalog.totally_unreachable() {
    return Err(unreachable_message(&catalog));
  }

  let (os, arch) = (HostOs::current(), HostArch::current());
  let mut available: Vec<SystemImage> = catalog
    .packages
    .iter()
    .filter_map(|p| package_to_system_image(p, os, arch))
    .filter(|i| !installed_keys.contains(&image_key(i)))
    .collect();
  sort_images(&mut available);
  Ok(available)
}

fn unreachable_message(catalog: &SystemImageCatalog) -> String {
  catalog
    .failure_summary()
    .unwrap_or_else(|| "could not reach the Android SDK repository".to_string())
}

/// Combined view: installed first (with on-disk sizes and update flags), then
/// advertised not-yet-installed entries.
///
/// A total network failure is reported through
/// [`ImageListing::repository_unreachable`] rather than being swallowed. The
/// previous behaviour returned `Ok` with an empty list, so an offline user saw
/// a plausible-looking catalogue that simply had nothing in it.
pub async fn list_all_images_detailed(sdk_path: &Path) -> Result<ImageListing, String> {
  let installed = list_installed_images_async(sdk_path).await?;
  let catalog = fetch_all_system_image_manifests().await;
  let unreachable = catalog.totally_unreachable();
  let warning = catalog.failure_summary();

  if unreachable {
    log::warn!(
      "system-image manifests unreachable: {}",
      unreachable_message(&catalog)
    );
    let mut images = installed;
    sort_images(&mut images);
    return Ok(ImageListing {
      images,
      repository_unreachable: true,
      warning,
    });
  }

  let images = merge_catalog(
    installed,
    &catalog.packages,
    HostOs::current(),
    HostArch::current(),
  );
  Ok(ImageListing {
    images,
    repository_unreachable: false,
    warning,
  })
}

/// Backwards-compatible view returning just the images.
pub async fn list_all_images(sdk_path: &Path) -> Result<Vec<SystemImage>, String> {
  Ok(list_all_images_detailed(sdk_path).await?.images)
}

/// The manifest that serves `package_path`: the system-image manifest of its
/// tag for an image, else the main manifest.
///
/// The image manifest is resolved through the tag table rather than by pasting
/// the tag into the URL, which is what made every AOSP (`default`), 16 KB-page
/// (`*_ps16k`), signed-Wear, Google TV and automotive-Play image permanently
/// uninstallable with what looked like a network error.
async fn manifest_for(package_path: &str) -> Result<Manifest, String> {
  if !package_path.starts_with("system-images;") {
    return fetch_main_manifest().await;
  }
  let (_, tag, _) = parse_system_image_package(package_path)
    .ok_or_else(|| format!("invalid system-image package: {package_path}"))?;
  let manifest_dir = tags::manifest_dir_for_path_tag(&tag).ok_or_else(|| {
    format!("unknown system-image tag `{tag}`; EmuFleet does not know which manifest serves it")
  })?;
  crate::sdk::repository::fetch_system_image_manifest(manifest_dir).await
}

/// Refuse a download whose licence the user has not accepted.
fn require_accepted(
  sdk_path: &Path,
  package_path: &str,
  license: Option<&License>,
) -> Result<(), String> {
  let Some(license) = license else {
    return Ok(());
  };
  if licenses::is_accepted(sdk_path, license).unwrap_or(false) {
    return Ok(());
  }
  Err(format!(
    "{package_path} needs the licence {} accepted before it can be downloaded.",
    license.id
  ))
}

/// Look up a package in the live manifest and install it: a system image, the
/// emulator or the platform tools. Its licence must already be accepted.
pub async fn install_package(
  app: &AppHandle,
  sdk_path: &Path,
  package_path: &str,
) -> Result<(), String> {
  let manifest = manifest_for(package_path).await?;
  let package = manifest
    .packages
    .iter()
    .find(|p| p.path == package_path)
    .cloned()
    .ok_or_else(|| format!("{package_path} is not in the repository manifest"))?;
  let archive = package
    .archive_for_host(HostOs::current(), HostArch::current())
    .ok_or_else(|| format!("no archive for {package_path} on this host"))?
    .clone();

  let license = package
    .license_id
    .as_ref()
    .and_then(|id| manifest.licenses.iter().find(|l| &l.id == id).cloned());
  require_accepted(sdk_path, package_path, license.as_ref())?;

  let cancel = installer::begin_install(package_path);
  let ctx = installer::InstallContext::new(app.clone(), cancel).with_license(license);
  let result = installer::install_package_with(sdk_path, &package, &archive, &ctx).await;
  installer::end_install(package_path);
  result
}

/// One SDK tool and whether the repository has a newer revision of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolStatus {
  /// `emulator` or `platform-tools`.
  pub package: String,
  pub display_name: String,
  pub installed_revision: Option<Revision>,
  pub available_revision: Option<Revision>,
  pub update_available: bool,
  /// The licence an update needs accepted.
  pub license_id: Option<String>,
}

/// The two tools EmuFleet installs, in the order they are shown.
pub const TOOL_PACKAGES: [&str; 2] = ["emulator", "platform-tools"];

/// Compare the installed tools with the manifest. Pure.
pub fn tool_statuses(sdk_path: &Path, main: &[Package]) -> Vec<ToolStatus> {
  TOOL_PACKAGES
    .iter()
    .map(|path| {
      let installed = installer::read_installed_metadata(&sdk_path.join(path));
      let advertised = main.iter().find(|p| p.path == *path);
      let installed_revision = installed.and_then(|m| m.revision);
      let available_revision = advertised.map(|p| p.revision);
      ToolStatus {
        package: (*path).to_string(),
        display_name: advertised
          .map(|p| p.display_name.clone())
          .unwrap_or_else(|| (*path).to_string()),
        update_available: matches!(
          (installed_revision, available_revision),
          (Some(local), Some(remote)) if remote > local
        ),
        installed_revision,
        available_revision,
        license_id: advertised.and_then(|p| p.license_id.clone()),
      }
    })
    .collect()
}

/// The tools with their update state, read against the live main manifest.
pub async fn list_tools(sdk_path: &Path) -> Result<Vec<ToolStatus>, String> {
  let main = fetch_main_manifest().await?;
  Ok(tool_statuses(sdk_path, &main.packages))
}

/// A device whose system image is not on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MissingImage {
  pub device_id: String,
  pub display_name: String,
  /// The image to download.
  pub package: String,
}

/// The image a device boots, from its AVD, else from its record.
fn image_of(store: &DeviceStore, device: &Device) -> Option<String> {
  store
    .avd_files(&device.id)
    .and_then(|(dir, avd)| crate::avd_manager::image_package_of(&dir.join(format!("{avd}.avd"))))
    .or_else(|| {
      Some(format!(
        "system-images;android-{};{};{}",
        device.api_level, device.tag, device.abi
      ))
    })
}

/// Devices whose image is gone, so a start cannot work.
pub fn missing_images(store: &DeviceStore, sdk_path: &Path) -> Vec<MissingImage> {
  let mut missing: Vec<MissingImage> = store
    .list()
    .into_iter()
    .filter_map(|device| {
      let package = image_of(store, &device)?;
      let dir = installer::install_target_dir(sdk_path, &package);
      (!dir.join("system.img").is_file()).then_some(MissingImage {
        device_id: device.id,
        display_name: device.display_name,
        package,
      })
    })
    .collect();
  missing.sort_by(|a, b| a.display_name.cmp(&b.display_name));
  missing
}

/// Devices that would break if a system image were removed.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ImageDependent {
  pub device_id: String,
  pub display_name: String,
  pub avd_name: String,
}

/// Devices in `store` that reference `package_path`.
///
/// Matching is on the image the AVD's `config.ini` names, in full: a device on
/// `android-36.1` does not use `android-36`. A device whose config cannot be
/// read is matched on its record.
pub fn devices_using_image(store: &DeviceStore, package_path: &str) -> Vec<ImageDependent> {
  if parse_system_image_package(package_path).is_none() {
    return Vec::new();
  }
  let mut dependents: Vec<ImageDependent> = store
    .list()
    .into_iter()
    .filter(|device| image_of(store, device).as_deref() == Some(package_path))
    .map(|device| ImageDependent {
      device_id: device.id,
      display_name: device.display_name,
      avd_name: device.avd_name,
    })
    .collect();
  dependents.sort_by(|a, b| a.display_name.cmp(&b.display_name));
  dependents
}

/// Error text for a refused uninstall.
fn in_use_message(package_path: &str, dependents: &[ImageDependent]) -> String {
  let names: Vec<&str> = dependents.iter().map(|d| d.display_name.as_str()).collect();
  format!(
    "{package_path} is still used by {} device{}: {}. Delete or re-target {} before removing the image.",
    dependents.len(),
    if dependents.len() == 1 { "" } else { "s" },
    names.join(", "),
    if dependents.len() == 1 { "it" } else { "them" }
  )
}

/// The refusal half of an uninstall: no image may be removed while a device
/// still references it.
///
/// The old implementation removed the directory unconditionally and its own doc
/// comment conceded that AVDs pointing at the image would simply stop working;
/// one click could brick an entire fleet.
///
/// Separate from the removal so a command can run this check on the calling
/// thread — it is one lock and a filter — and hand the multi-gigabyte unlink to
/// a blocking worker.
pub fn refuse_uninstall_while_in_use(
  store: &DeviceStore,
  package_path: &str,
) -> Result<(), String> {
  let dependents = devices_using_image(store, package_path);
  if dependents.is_empty() {
    return Ok(());
  }
  Err(in_use_message(package_path, &dependents))
}

/// Remove an image even though devices depend on it. Only for an explicit,
/// informed confirmation from the user.
pub fn force_uninstall_system_image(sdk_path: &Path, package_path: &str) -> Result<(), String> {
  installer::uninstall_package(sdk_path, package_path)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::device::{Device, DeviceStatus};
  use tempfile::TempDir;

  fn api(text: &str) -> ApiLevel {
    ApiLevel::parse(text).expect("api level")
  }

  fn make_fake_sdk(images: &[(&str, &str, &str)]) -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    for &(api, tag, abi) in images {
      let p = dir
        .path()
        .join("system-images")
        .join(format!("android-{api}"))
        .join(tag)
        .join(abi);
      fs::create_dir_all(&p).expect("mkdir");
      fs::write(p.join("system.img"), vec![0u8; 1024]).expect("write img");
    }
    dir
  }

  fn pkg(path: &str, revision: Revision) -> Package {
    Package {
      path: path.to_string(),
      display_name: format!("Display for {path}"),
      channel_id: "channel-0".to_string(),
      revision,
      license_id: Some("android-sdk-license".to_string()),
      archives: vec![crate::sdk::repository::Archive {
        url: "https://example.test/a.zip".to_string(),
        size: 1_000,
        checksum: "a".repeat(40),
        checksum_type: crate::sdk::repository::ChecksumKind::Sha1,
        host_os: None,
        host_arch: None,
      }],
    }
  }

  fn rev(major: u32) -> Revision {
    Revision {
      major,
      minor: 0,
      micro: 0,
    }
  }

  #[test]
  fn list_installed_returns_empty_for_missing_root() {
    let dir = TempDir::new().expect("tempdir");
    assert!(list_installed_images(dir.path()).expect("ok").is_empty());
  }

  #[test]
  fn list_installed_parses_layout() {
    let sdk = make_fake_sdk(&[
      ("34", "google_apis", "arm64-v8a"),
      ("34", "google_apis", "x86_64"),
      ("35", "default", "arm64-v8a"),
    ]);
    let images = list_installed_images(sdk.path()).expect("ok");
    assert_eq!(images.len(), 3);
    assert_eq!(images[0].api_level, api("35"));
    assert!(images[0].installed);
    assert!(images[0].size_bytes.expect("size") > 0);
    assert_eq!(
      images[0].package,
      "system-images;android-35;default;arm64-v8a"
    );
  }

  #[test]
  fn list_installed_keeps_non_integer_api_directories() {
    // The exact regression: a `u8` parse dropped every one of these AFTER a
    // successful install, so the image vanished from the UI.
    let sdk = make_fake_sdk(&[
      ("36.1", "google_apis", "arm64-v8a"),
      ("37.0", "google_apis", "arm64-v8a"),
      ("37.2-beta1", "google_apis", "arm64-v8a"),
      ("35-ext15", "google_apis", "arm64-v8a"),
      ("CANARY", "google_apis", "arm64-v8a"),
    ]);
    let images = list_installed_images(sdk.path()).expect("ok");
    assert_eq!(images.len(), 5);
    let levels: Vec<String> = images.iter().map(|i| i.api_level.to_string()).collect();
    for expected in ["36.1", "37.0", "37.2-beta1", "35-ext15", "CANARY"] {
      assert!(
        levels.contains(&expected.to_string()),
        "{expected} missing from {levels:?}"
      );
    }
    // Newest first: the codename leads.
    assert_eq!(images[0].api_level.to_string(), "CANARY");
  }

  #[test]
  fn installed_package_id_round_trips_a_dotted_level() {
    let sdk = make_fake_sdk(&[("36.1", "google_apis", "arm64-v8a")]);
    let images = list_installed_images(sdk.path()).expect("ok");
    assert_eq!(
      images[0].package,
      "system-images;android-36.1;google_apis;arm64-v8a"
    );
    assert_eq!(images[0].api_major, Some(36));
  }

  #[test]
  fn a_codename_image_has_no_numeric_api() {
    let sdk = make_fake_sdk(&[("CANARY", "google_apis", "arm64-v8a")]);
    let images = list_installed_images(sdk.path()).expect("ok");
    assert_eq!(images[0].api_major, None);
    assert!(images[0].preview);
  }

  #[test]
  fn preview_releases_are_flagged_and_stable_ones_are_not() {
    let sdk = make_fake_sdk(&[
      ("34", "google_apis", "arm64-v8a"),
      ("36.1", "google_apis", "arm64-v8a"),
      ("35-ext15", "google_apis", "arm64-v8a"),
      ("37.2-beta1", "google_apis", "arm64-v8a"),
      ("CANARY", "google_apis", "arm64-v8a"),
    ]);
    let images = list_installed_images(sdk.path()).expect("ok");
    let previews: Vec<String> = images
      .iter()
      .filter(|i| i.preview)
      .map(|i| i.api_level.to_string())
      .collect();
    assert_eq!(previews, vec!["CANARY", "37.2-beta1"]);
  }

  #[test]
  fn list_installed_skips_dirs_without_system_img() {
    let dir = TempDir::new().expect("tempdir");
    let bare = dir
      .path()
      .join("system-images")
      .join("android-30")
      .join("default")
      .join("x86_64");
    fs::create_dir_all(&bare).expect("mkdir");
    fs::write(bare.join("README"), b"no img here").expect("write");
    assert!(list_installed_images(dir.path()).expect("ok").is_empty());
  }

  #[test]
  fn list_installed_recognises_ranchu_kernel() {
    let dir = TempDir::new().expect("tempdir");
    let p = dir
      .path()
      .join("system-images")
      .join("android-30")
      .join("default")
      .join("x86_64");
    fs::create_dir_all(&p).expect("mkdir");
    fs::write(p.join("kernel-ranchu"), vec![0u8; 16]).expect("write kernel");
    assert_eq!(list_installed_images(dir.path()).expect("ok").len(), 1);
  }

  #[test]
  fn list_installed_ignores_a_directory_without_the_android_prefix() {
    let dir = TempDir::new().expect("tempdir");
    fs::create_dir_all(
      dir
        .path()
        .join("system-images")
        .join("not-an-api")
        .join("default")
        .join("x86_64"),
    )
    .expect("mkdir");
    assert!(list_installed_images(dir.path()).expect("ok").is_empty());
  }

  #[test]
  fn list_installed_reads_the_recorded_revision() {
    let sdk = make_fake_sdk(&[("34", "google_apis", "arm64-v8a")]);
    let image_dir = sdk
      .path()
      .join("system-images/android-34/google_apis/arm64-v8a");
    fs::write(
      image_dir.join("source.properties"),
      "Pkg.Revision=12\nPkg.Desc=Google APIs Image\nAndroidVersion.ApiLevel=34\n",
    )
    .expect("write");

    let images = list_installed_images(sdk.path()).expect("ok");
    assert_eq!(images[0].installed_revision, Some(rev(12)));
    assert_eq!(images[0].display_name, "Google APIs Image");
  }

  #[tokio::test]
  async fn async_scan_matches_the_blocking_scan() {
    let sdk = make_fake_sdk(&[("34", "google_apis", "arm64-v8a")]);
    let blocking = list_installed_images(sdk.path()).expect("ok");
    let async_result = list_installed_images_async(sdk.path()).await.expect("ok");
    assert_eq!(blocking.len(), async_result.len());
    assert_eq!(blocking[0].package, async_result[0].package);
  }

  #[test]
  fn dir_size_sums_files_recursively() {
    let dir = TempDir::new().expect("tempdir");
    fs::write(dir.path().join("a.bin"), vec![0u8; 100]).expect("write");
    fs::create_dir(dir.path().join("nested")).expect("mkdir");
    fs::write(dir.path().join("nested/b.bin"), vec![0u8; 250]).expect("write");
    assert_eq!(dir_size(dir.path()).expect("ok"), 350);
  }

  #[test]
  fn parse_system_image_package_extracts_components() {
    let (api_level, tag, abi) =
      parse_system_image_package("system-images;android-34;google_apis;arm64-v8a").expect("parsed");
    assert_eq!(api_level, api("34"));
    assert_eq!(tag, "google_apis");
    assert_eq!(abi, "arm64-v8a");
  }

  #[test]
  fn parse_system_image_package_accepts_every_real_api_form() {
    for path in [
      "system-images;android-36.1;google_apis;arm64-v8a",
      "system-images;android-35-ext15;google_apis;x86_64",
      "system-images;android-37.2-beta1;google_apis;arm64-v8a",
      "system-images;android-CANARY;google_apis;arm64-v8a",
    ] {
      assert!(parse_system_image_package(path).is_some(), "{path}");
    }
  }

  #[test]
  fn parse_system_image_package_rejects_malformed() {
    assert!(parse_system_image_package("platform-tools").is_none());
    assert!(parse_system_image_package("system-images;android-34;tag").is_none());
    assert!(parse_system_image_package("system-images;v34;tag;abi").is_none());
    assert!(parse_system_image_package("system-images;android-34;;abi").is_none());
    assert!(parse_system_image_package("system-images;android-34;tag;").is_none());
  }

  #[test]
  fn package_id_formats_canonical_string() {
    assert_eq!(
      package_id(&api("34"), "google_apis", "arm64-v8a"),
      "system-images;android-34;google_apis;arm64-v8a"
    );
    assert_eq!(
      package_id(&api("36.1"), "google_apis", "arm64-v8a"),
      "system-images;android-36.1;google_apis;arm64-v8a"
    );
  }

  // -- merge / update detection --------------------------------------------

  #[test]
  fn merge_flags_an_available_update() {
    let sdk = make_fake_sdk(&[("34", "google_apis", "arm64-v8a")]);
    let image_dir = sdk
      .path()
      .join("system-images/android-34/google_apis/arm64-v8a");
    fs::write(image_dir.join("source.properties"), "Pkg.Revision=12\n").expect("write");
    let installed = list_installed_images(sdk.path()).expect("ok");

    let merged = merge_catalog(
      installed,
      &[pkg(
        "system-images;android-34;google_apis;arm64-v8a",
        rev(14),
      )],
      HostOs::current(),
      HostArch::current(),
    );
    assert_eq!(merged.len(), 1, "an installed image must not be duplicated");
    assert!(merged[0].update_available);
    assert_eq!(merged[0].installed_revision, Some(rev(12)));
    assert_eq!(merged[0].available_revision, Some(rev(14)));
  }

  #[test]
  fn merge_does_not_flag_a_current_install() {
    let sdk = make_fake_sdk(&[("34", "google_apis", "arm64-v8a")]);
    fs::write(
      sdk
        .path()
        .join("system-images/android-34/google_apis/arm64-v8a/source.properties"),
      "Pkg.Revision=14\n",
    )
    .expect("write");
    let merged = merge_catalog(
      list_installed_images(sdk.path()).expect("ok"),
      &[pkg(
        "system-images;android-34;google_apis;arm64-v8a",
        rev(14),
      )],
      HostOs::current(),
      HostArch::current(),
    );
    assert!(!merged[0].update_available);
  }

  #[test]
  fn merge_never_guesses_an_update_without_a_local_revision() {
    // No source.properties: an install from before version tracking existed.
    let sdk = make_fake_sdk(&[("34", "google_apis", "arm64-v8a")]);
    let merged = merge_catalog(
      list_installed_images(sdk.path()).expect("ok"),
      &[pkg(
        "system-images;android-34;google_apis;arm64-v8a",
        rev(99),
      )],
      HostOs::current(),
      HostArch::current(),
    );
    assert_eq!(merged[0].installed_revision, None);
    assert!(!merged[0].update_available);
    assert_eq!(merged[0].available_revision, Some(rev(99)));
  }

  #[test]
  fn merge_appends_images_that_are_not_installed() {
    let merged = merge_catalog(
      Vec::new(),
      &[
        pkg("system-images;android-36.1;google_apis;arm64-v8a", rev(3)),
        pkg("system-images;android-34;default;x86_64", rev(9)),
        pkg("not-a-system-image", rev(1)),
      ],
      HostOs::current(),
      HostArch::current(),
    );
    assert_eq!(merged.len(), 2, "the non-image package must be skipped");
    assert_eq!(merged[0].api_level.to_string(), "36.1");
    assert!(!merged[0].installed);
  }

  #[test]
  fn merge_sorts_newest_first() {
    let merged = merge_catalog(
      Vec::new(),
      &[
        pkg("system-images;android-34;google_apis;x86_64", rev(1)),
        pkg("system-images;android-CANARY;google_apis;x86_64", rev(1)),
        pkg("system-images;android-36.1;google_apis;x86_64", rev(1)),
      ],
      HostOs::current(),
      HostArch::current(),
    );
    let order: Vec<String> = merged.iter().map(|i| i.api_level.to_string()).collect();
    assert_eq!(order, vec!["CANARY", "36.1", "34"]);
  }

  // -- dependency guard ----------------------------------------------------

  fn device_store(devices: &[(&str, u16, &str, &str)]) -> (TempDir, DeviceStore) {
    let dir = TempDir::new().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    for &(id, api_level, tag, abi) in devices {
      store
        .insert(Device {
          id: id.to_string(),
          display_name: format!("Device {id}"),
          avd_name: format!("emufleet_{id}"),
          preset_id: "google-pixel-8-2023".to_string(),
          api_level,
          abi: abi.to_string(),
          tag: tag.to_string(),
          status: DeviceStatus::Stopped,
          created_at: "2026-08-29T00:00:00Z".to_string(),
          ..Device::default()
        })
        .expect("insert");
    }
    (dir, store)
  }

  #[test]
  fn devices_using_image_finds_exact_matches() {
    let (_dir, store) = device_store(&[
      ("a", 34, "google_apis", "arm64-v8a"),
      ("b", 34, "google_apis", "x86_64"),
      ("c", 35, "google_apis", "arm64-v8a"),
      ("d", 34, "default", "arm64-v8a"),
    ]);
    let users = devices_using_image(&store, "system-images;android-34;google_apis;arm64-v8a");
    assert_eq!(users.len(), 1);
    assert_eq!(users[0].device_id, "a");
    assert_eq!(users[0].avd_name, "emufleet_a");
  }

  #[test]
  fn devices_using_image_returns_nothing_for_an_unused_image() {
    let (_dir, store) = device_store(&[("a", 34, "google_apis", "arm64-v8a")]);
    assert!(devices_using_image(&store, "system-images;android-35;default;x86_64").is_empty());
    assert!(devices_using_image(&store, "garbage").is_empty());
  }

  /// What `uninstall_system_image_cmd` does, in the order it does it: refuse
  /// while anything depends on the image, then remove it. The command splits
  /// the two so only the removal runs on a blocking worker; the policy is the
  /// same, and this is what pins it.
  fn uninstall_checked(
    store: &DeviceStore,
    sdk_path: &Path,
    package_path: &str,
  ) -> Result<(), String> {
    refuse_uninstall_while_in_use(store, package_path)?;
    force_uninstall_system_image(sdk_path, package_path)
  }

  #[test]
  fn uninstall_is_refused_while_a_device_uses_the_image() {
    let (_dir, store) = device_store(&[("a", 34, "google_apis", "arm64-v8a")]);
    let sdk = make_fake_sdk(&[("34", "google_apis", "arm64-v8a")]);
    let target = sdk
      .path()
      .join("system-images/android-34/google_apis/arm64-v8a");

    let error = uninstall_checked(
      &store,
      sdk.path(),
      "system-images;android-34;google_apis;arm64-v8a",
    )
    .expect_err("must refuse");
    assert!(error.contains("Device a"), "{error}");
    assert!(error.contains("still used by 1 device"), "{error}");
    assert!(target.exists(), "the image must not have been removed");
  }

  #[test]
  fn uninstall_message_lists_every_dependent() {
    let (_dir, store) = device_store(&[
      ("a", 34, "google_apis", "arm64-v8a"),
      ("b", 34, "google_apis", "arm64-v8a"),
    ]);
    let sdk = make_fake_sdk(&[("34", "google_apis", "arm64-v8a")]);
    let error = uninstall_checked(
      &store,
      sdk.path(),
      "system-images;android-34;google_apis;arm64-v8a",
    )
    .expect_err("must refuse");
    assert!(error.contains("2 devices"), "{error}");
    assert!(error.contains("Device a"), "{error}");
    assert!(error.contains("Device b"), "{error}");
  }

  #[test]
  fn uninstall_proceeds_when_nothing_depends_on_the_image() {
    let (_dir, store) = device_store(&[("a", 35, "google_apis", "arm64-v8a")]);
    let sdk = make_fake_sdk(&[("34", "google_apis", "arm64-v8a")]);
    let target = sdk
      .path()
      .join("system-images/android-34/google_apis/arm64-v8a");
    uninstall_checked(
      &store,
      sdk.path(),
      "system-images;android-34;google_apis;arm64-v8a",
    )
    .expect("no dependents");
    assert!(!target.exists());
  }

  #[test]
  fn force_uninstall_ignores_dependents() {
    let sdk = make_fake_sdk(&[("34", "google_apis", "arm64-v8a")]);
    let target = sdk
      .path()
      .join("system-images/android-34/google_apis/arm64-v8a");
    force_uninstall_system_image(sdk.path(), "system-images;android-34;google_apis;arm64-v8a")
      .expect("forced");
    assert!(!target.exists());
  }

  /// `android-35-ext15` and `android-36.1` are their own directories upstream,
  /// and a device can only ever reference a plain `android-<int>` one. Matching
  /// on the major number alone made removing an extension image look like it
  /// would break a device on the base level, and refused a safe uninstall.
  #[test]
  fn an_extension_or_dotted_image_is_not_the_base_levels_image() {
    let (dir, store) = device_store(&[("a", 35, "google_apis", "arm64-v8a")]);
    for package in [
      "system-images;android-35-ext15;google_apis;arm64-v8a",
      "system-images;android-35.1;google_apis;arm64-v8a",
    ] {
      assert!(
        devices_using_image(&store, package).is_empty(),
        "{package} is a different image from the one the device uses"
      );
      assert!(
        refuse_uninstall_while_in_use(&store, package).is_ok(),
        "{package} must not be refused"
      );
    }
    // The device's own image is still recognised.
    assert_eq!(
      devices_using_image(&store, "system-images;android-35;google_apis;arm64-v8a").len(),
      1
    );
    drop(dir);
  }

  #[test]
  fn a_codename_image_matches_no_device() {
    // Devices store an integer API level, so a codename image can never be the
    // one a device references. It must not be treated as a wildcard.
    let (_dir, store) = device_store(&[("a", 34, "google_apis", "arm64-v8a")]);
    assert!(
      devices_using_image(&store, "system-images;android-CANARY;google_apis;arm64-v8a").is_empty()
    );
  }
}
