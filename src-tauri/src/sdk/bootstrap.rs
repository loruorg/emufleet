//! First-run SDK bootstrap. Pure-native: no Java, no sdkmanager.
//!
//! Both manifests (main + the chosen sys-img manifest) fetch concurrently, then
//! platform-tools, emulator, and the default system image install concurrently
//! too — they hit different URLs and write to different directories, so there
//! is no contention. The frontend renders per-package progress bars; users see
//! all three downloads moving at once instead of one at a time.
//!
//! Concurrency here is `join_all`, not `try_join!`. `try_join!` returns on the
//! first error and **drops the other two futures**, so one failed manifest or
//! one reset connection threw away two healthy multi-hundred-megabyte
//! downloads. Now every download runs to completion and the errors are
//! collected.
//!
//! The system image is not a constant any more. It is the newest *stable*
//! `google_apis` image the fetched manifest publishes for this host's ABI (see
//! [`newest_stable_image`]); the old hard-coded API 34 is only the fallback.

use crate::paths;
use crate::sdk::api_level::ApiLevel;
use crate::sdk::installer::{self, CancellationToken, InstallContext};
use crate::sdk::licenses::{self, License};
use crate::sdk::repository::{
  self, HostArch, HostOs, HostSupport, Manifest, Package, evaluate_host_support,
  fetch_main_manifest, fetch_manifest_for_tag,
};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::AppHandle;

/// API level installed when the manifest offers no stable image for this host.
const DEFAULT_SYSTEM_IMAGE_API: u32 = 34;
/// The tag of the default image. The rest of the app models the default as
/// `google_apis` (it is what `create_avd` and the image list are tested
/// against), so that stays the default family.
pub const DEFAULT_SYSTEM_IMAGE_TAG: &str = "google_apis";
/// Tags a phone preset can boot, best first. TV, Wear, Automotive, XR and the
/// 16 KB page-size images are left out: a phone profile on any of them is not
/// the device a first-run user expects.
pub const PHONE_TAGS: &[&str] = &[DEFAULT_SYSTEM_IMAGE_TAG, "google_apis_playstore", "default"];

/// The system-image ABI that runs natively on this host. The emulator does not
/// translate between CPU architectures.
pub fn pick_default_abi() -> &'static str {
  #[cfg(target_arch = "aarch64")]
  {
    "arm64-v8a"
  }
  #[cfg(not(target_arch = "aarch64"))]
  {
    "x86_64"
  }
}

fn find_package<'a>(packages: &'a [Package], path: &str) -> Option<&'a Package> {
  packages.iter().find(|p| p.path == path)
}

/// Licence body a package references, if the manifest defined it.
fn license_for(manifest: &Manifest, package: &Package) -> Option<License> {
  let id = package.license_id.as_ref()?;
  manifest.licenses.iter().find(|l| &l.id == id).cloned()
}

async fn install_one(
  sdk_root: PathBuf,
  package: Package,
  license: Option<License>,
  host_os: HostOs,
  host_arch: HostArch,
  ctx: InstallContext,
) -> Result<(), String> {
  let archive = package
    .archive_for_host(host_os, host_arch)
    .ok_or_else(|| format!("no archive for {} on this host", package.path))?
    .clone();
  installer::install_package_with(&sdk_root, &package, &archive, &ctx.with_license(license)).await
}

/// The fallback image path, used only when a manifest has nothing better.
fn default_system_image_path() -> String {
  let abi = pick_default_abi();
  format!("system-images;android-{DEFAULT_SYSTEM_IMAGE_API};{DEFAULT_SYSTEM_IMAGE_TAG};{abi}")
}

/// The newest stable image for `tag` and `abi` that this host can download,
/// with its API level.
///
/// Stable means a plain integer level: no dotted minor (`36.1`, `37.0`), no
/// SDK extension (`35-ext15`), no preview qualifier (`37.2-beta1`) and no
/// codename (`CANARY`, `canary-20261007`). Every one of those is published on
/// `channel-0` beside the real releases, so the channel cannot tell them
/// apart. A plain integer is also the only form `avd_manager::create_avd` can
/// point an AVD at, because it writes `system-images/android-{level}` from an
/// integer: picking `37.0` would install an image no device could use.
pub fn newest_stable_image<'a>(
  packages: &'a [Package],
  tag: &str,
  abi: &str,
  host_os: HostOs,
  host_arch: HostArch,
) -> Option<(u32, &'a Package)> {
  packages
    .iter()
    .filter_map(|package| {
      let (level, package_tag, package_abi) =
        crate::sdk::manager::parse_system_image_package(&package.path)?;
      let api = stable_api(&level)?;
      (package_tag == tag
        && package_abi == abi
        && package.archive_for_host(host_os, host_arch).is_some())
      .then_some((api, package))
    })
    .max_by_key(|(api, _)| *api)
}

/// The integer of a plain, device-creatable API level.
fn stable_api(level: &ApiLevel) -> Option<u32> {
  let api = level.major().filter(|_| level.is_plain_integer())?;
  // `create_avd` stores the level in a `u8`.
  (api <= u32::from(u8::MAX)).then_some(api)
}

/// The image path the bootstrap installs for this manifest: the newest stable
/// `google_apis` image for this host, else the old constant.
pub fn choose_system_image_path(sys_img: &[Package]) -> String {
  newest_stable_image(
    sys_img,
    DEFAULT_SYSTEM_IMAGE_TAG,
    pick_default_abi(),
    HostOs::current(),
    HostArch::current(),
  )
  .map(|(_, package)| package.path.clone())
  .unwrap_or_else(default_system_image_path)
}

/// Which of the three bootstrap packages to install.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
  pub platform_tools: bool,
  pub emulator: bool,
  pub system_image: bool,
}

impl Selection {
  pub const ALL: Self = Self {
    platform_tools: true,
    emulator: true,
    system_image: true,
  };

  pub fn is_empty(self) -> bool {
    !(self.platform_tools || self.emulator || self.system_image)
  }

  fn needs_main_manifest(self) -> bool {
    self.platform_tools || self.emulator
  }
}

/// What the bootstrap does about the licences its packages reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LicensePolicy {
  /// Record each licence in the package's `package.xml` and nothing more. The
  /// original behaviour of `bootstrap_sdk_cmd`, kept for it.
  RecordOnly,
  /// The user accepted the licences: write `<sdk>/licenses/<id>` for each one
  /// before downloading anything.
  Accept,
  /// Download nothing whose licence is not already accepted in
  /// `<sdk>/licenses/`.
  RequireAccepted,
}

/// How one bootstrap runs.
#[derive(Debug, Clone)]
pub struct BootstrapOptions {
  pub selection: Selection,
  pub licenses: LicensePolicy,
  /// Checked between stages. `cancel_bootstrap` cancels it.
  pub cancel: CancellationToken,
}

/// What a planned package is for. The setup screen draws one part per role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageRole {
  PlatformTools,
  Emulator,
  SystemImage,
}

/// One package a bootstrap will install.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlannedPackage {
  pub path: String,
  pub role: PackageRole,
  /// Archive size for this host, in bytes.
  pub size: u64,
}

/// The packages a bootstrap will install, resolved from the live manifests,
/// before anything is downloaded.
#[derive(Debug, Clone, Default)]
pub struct BootstrapPlan {
  planned: Vec<(Package, Option<License>, PackageRole)>,
}

impl BootstrapPlan {
  pub fn packages(&self) -> Vec<PlannedPackage> {
    let (os, arch) = (HostOs::current(), HostArch::current());
    self
      .planned
      .iter()
      .map(|(package, _, role)| PlannedPackage {
        path: package.path.clone(),
        role: *role,
        size: package.archive_for_host(os, arch).map_or(0, |a| a.size),
      })
      .collect()
  }

  /// Bytes to download, before what is already in the cache.
  pub fn download_bytes(&self) -> u64 {
    self.packages().iter().map(|p| p.size).sum()
  }

  /// The image this plan installs, when it installs one.
  pub fn system_image(&self) -> Option<String> {
    self
      .planned
      .iter()
      .find(|(_, _, role)| *role == PackageRole::SystemImage)
      .map(|(package, _, _)| package.path.clone())
  }

  fn with_licenses(&self) -> Vec<(Package, Option<License>)> {
    self
      .planned
      .iter()
      .map(|(package, license, _)| (package.clone(), license.clone()))
      .collect()
  }
}

/// An Android version setup can install, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImageChoice {
  pub package: String,
  pub api_level: ApiLevel,
  pub size: u64,
  /// The one setup picks when the user does not.
  pub default: bool,
}

/// The `google_apis` images for this host that a device can use: a final
/// release with an API number, no preview, no SDK extension. Pure.
pub fn image_choices(
  sys_img: &[Package],
  abi: &str,
  host_os: HostOs,
  host_arch: HostArch,
) -> Vec<ImageChoice> {
  let default = newest_stable_image(sys_img, DEFAULT_SYSTEM_IMAGE_TAG, abi, host_os, host_arch)
    .map(|(_, package)| package.path.clone());
  let mut choices: Vec<ImageChoice> = sys_img
    .iter()
    .filter_map(|package| {
      let (level, tag, package_abi) =
        crate::sdk::manager::parse_system_image_package(&package.path)?;
      let archive = package.archive_for_host(host_os, host_arch)?;
      (tag == DEFAULT_SYSTEM_IMAGE_TAG
        && package_abi == abi
        && level.major().is_some()
        && !level.is_preview()
        && level.extension() == 0)
        .then(|| ImageChoice {
          default: default.as_deref() == Some(package.path.as_str()),
          package: package.path.clone(),
          api_level: level,
          size: archive.size,
        })
    })
    .collect();
  choices.sort_by(|a, b| b.api_level.cmp(&a.api_level));
  choices
}

/// What one bootstrap did.
#[derive(Debug, Clone, Default)]
pub struct BootstrapOutcome {
  pub sdk_root: PathBuf,
  /// Package paths installed by this run.
  pub installed: Vec<String>,
  /// The system image this run installed, when it installed one.
  pub system_image: Option<String>,
}

/// The licence ids among `planned` that are not accepted under `sdk_root`, in
/// order and without repeats. A package that declares no licence is not
/// licence-gated.
pub fn unaccepted_licenses(sdk_root: &Path, planned: &[(Package, Option<License>)]) -> Vec<String> {
  let mut missing: Vec<String> = Vec::new();
  for (_, license) in planned {
    let Some(license) = license else {
      continue;
    };
    if !licenses::is_accepted(sdk_root, license).unwrap_or(false) && !missing.contains(&license.id)
    {
      missing.push(license.id.clone());
    }
  }
  missing
}

/// Apply `policy` before anything is downloaded.
fn settle_licenses(
  sdk_root: &Path,
  planned: &[(Package, Option<License>)],
  policy: LicensePolicy,
) -> Result<(), String> {
  match policy {
    LicensePolicy::RecordOnly => Ok(()),
    LicensePolicy::Accept => {
      for license in planned.iter().filter_map(|(_, license)| license.as_ref()) {
        licenses::accept(sdk_root, license)?;
      }
      Ok(())
    }
    LicensePolicy::RequireAccepted => {
      let missing = unaccepted_licenses(sdk_root, planned);
      if missing.is_empty() {
        return Ok(());
      }
      let packages: Vec<&str> = planned
        .iter()
        .filter(|(_, license)| license.as_ref().is_some_and(|l| missing.contains(&l.id)))
        .map(|(package, _)| package.path.as_str())
        .collect();
      Err(format!(
        "{} need the Android SDK licence {} accepted before they can be downloaded.",
        packages.join(", "),
        missing.join(", ")
      ))
    }
  }
}

fn pick_system_image(sys_img: &[Package]) -> Result<Package, String> {
  let target_path = choose_system_image_path(sys_img);
  find_package(sys_img, &target_path)
    .cloned()
    .ok_or_else(|| format!("{target_path} not found in manifest"))
}

fn no_phone_image(image: &str) -> String {
  format!(
    "{image} is not a phone image for this computer. \
     https://emufleet.com/android-emulator-system-images lists the images."
  )
}

/// The tag whose manifest lists `image`, or the default tag. Pure.
fn tag_to_read(image: Option<&str>) -> Result<String, String> {
  let Some(image) = image else {
    return Ok(DEFAULT_SYSTEM_IMAGE_TAG.to_string());
  };
  crate::sdk::manager::parse_system_image_package(image)
    .map(|(_, tag, _)| tag)
    .filter(|tag| PHONE_TAGS.contains(&tag.as_str()))
    .ok_or_else(|| no_phone_image(image))
}

/// Whether the first device, a phone, can boot `package` on this host. Pure.
fn boots_a_phone(package: &Package, abi: &str, host_os: HostOs, host_arch: HostArch) -> bool {
  crate::sdk::manager::parse_system_image_package(&package.path).is_some_and(
    |(level, tag, package_abi)| {
      PHONE_TAGS.contains(&tag.as_str()) && package_abi == abi && level.major().is_some()
    },
  ) && package.archive_for_host(host_os, host_arch).is_some()
}

/// The image the user named, or the default. The setup screen offers fewer
/// ([`image_choices`]); a command line can name each one that works.
fn chosen_system_image(sys_img: &[Package], chosen: Option<&str>) -> Result<Package, String> {
  let Some(chosen) = chosen else {
    return pick_system_image(sys_img);
  };
  let fits = |package: &Package| {
    boots_a_phone(
      package,
      pick_default_abi(),
      HostOs::current(),
      HostArch::current(),
    )
  };
  if !sys_img.iter().any(|p| p.path == chosen && fits(p)) {
    return Err(no_phone_image(chosen));
  }
  find_package(sys_img, chosen)
    .cloned()
    .ok_or_else(|| format!("{chosen} not found in manifest"))
}

/// Combine the outcomes of the concurrent installs into one result.
///
/// Every failure is reported, not just the first, because with `join_all` all
/// three actually ran.
fn combine_install_results(results: Vec<(String, Result<(), String>)>) -> Result<(), String> {
  let failures: Vec<String> = results
    .into_iter()
    .filter_map(|(path, result)| result.err().map(|error| format!("{path}: {error}")))
    .collect();
  if failures.is_empty() {
    return Ok(());
  }
  // A cancel stops every package at once. That is one cancel, not a list of
  // failures.
  if failures.iter().all(|f| f.ends_with(installer::CANCELLED)) {
    return Err(installer::CANCELLED.to_string());
  }
  Err(failures.join("; "))
}

/// Fetch whichever of the two manifests `selection` needs, concurrently,
/// reporting both errors if both fail.
async fn fetch_bootstrap_manifests(
  selection: Selection,
  image_tag: &str,
) -> Result<(Option<Manifest>, Option<Manifest>), String> {
  let main = async {
    if selection.needs_main_manifest() {
      fetch_main_manifest().await.map(Some)
    } else {
      Ok(None)
    }
  };
  let sys_img = async {
    if selection.system_image {
      fetch_manifest_for_tag(image_tag).await.map(Some)
    } else {
      Ok(None)
    }
  };
  let (main, sys_img) = tokio::join!(main, sys_img);
  match (main, sys_img) {
    (Ok(main), Ok(sys_img)) => Ok((main, sys_img)),
    (Err(a), Err(b)) => Err(format!("main manifest: {a}; system-image manifest: {b}")),
    (Err(a), _) => Err(format!("main manifest: {a}")),
    (_, Err(b)) => Err(format!("system-image manifest: {b}")),
  }
}

/// Check the host before downloading a gigabyte that cannot run.
pub async fn preflight_host() -> Result<HostSupport, String> {
  let manifest = fetch_main_manifest().await?;
  Ok(evaluate_host_support(
    &manifest.packages,
    HostOs::current(),
    HostArch::current(),
  ))
}

// ---------------------------------------------------------------------------
// Cancellation of a whole bootstrap
// ---------------------------------------------------------------------------

/// The bootstrap or setup currently running, if any: its token, checked
/// between stages, the package paths it has started installing, and how many
/// runs share it.
struct Session {
  token: Option<CancellationToken>,
  packages: Vec<String>,
  holders: usize,
}

fn with_session<T>(f: impl FnOnce(&mut Session) -> T) -> T {
  static SESSION: Mutex<Session> = Mutex::new(Session {
    token: None,
    packages: Vec::new(),
    holders: 0,
  });
  let mut guard = match SESSION.lock() {
    Ok(guard) => guard,
    Err(poisoned) => poisoned.into_inner(),
  };
  f(&mut guard)
}

/// Registers a run with [`cancel_bootstrap`] and unregisters it on drop, so a
/// run that returns early on `?` still leaves nothing behind.
pub struct SessionGuard {
  token: CancellationToken,
}

impl SessionGuard {
  /// Start a run. Runs that overlap share one token, so one cancel stops all
  /// of them; a token that was already cancelled is not handed to a new run.
  pub fn begin() -> Self {
    let token = with_session(|session| {
      if session
        .token
        .as_ref()
        .is_none_or(CancellationToken::is_cancelled)
      {
        session.token = Some(CancellationToken::new());
      }
      session.holders += 1;
      session.token.clone().unwrap_or_default()
    });
    Self { token }
  }

  pub fn token(&self) -> CancellationToken {
    self.token.clone()
  }
}

impl Drop for SessionGuard {
  fn drop(&mut self) {
    with_session(|session| {
      session.holders = session.holders.saturating_sub(1);
      if session.holders == 0 {
        session.token = None;
        session.packages.clear();
      }
    });
  }
}

fn track_package(path: &str) {
  with_session(|session| {
    if !session.packages.iter().any(|p| p == path) {
      session.packages.push(path.to_string());
    }
  });
}

/// Fail with the installer's own cancellation sentinel once `token` is
/// cancelled, so callers branch on one error text.
pub fn check_cancelled(token: &CancellationToken) -> Result<(), String> {
  if token.is_cancelled() {
    return Err(installer::CANCELLED.to_string());
  }
  Ok(())
}

// ---------------------------------------------------------------------------
// The bootstrap
// ---------------------------------------------------------------------------

pub async fn bootstrap_sdk(app: &AppHandle) -> Result<PathBuf, String> {
  let guard = SessionGuard::begin();
  let outcome = bootstrap_sdk_with(
    app,
    BootstrapOptions {
      selection: Selection::ALL,
      licenses: LicensePolicy::RecordOnly,
      cancel: guard.token(),
    },
  )
  .await?;
  Ok(outcome.sdk_root)
}

/// Install the selected bootstrap packages into the managed SDK.
pub async fn bootstrap_sdk_with(
  app: &AppHandle,
  options: BootstrapOptions,
) -> Result<BootstrapOutcome, String> {
  let plan = plan(options.selection, None, &options.cancel).await?;
  install(app, plan, options.licenses, &options.cancel).await
}

/// Resolve what `selection` needs from the live manifests. Downloads nothing.
/// The manifest fetch stops at once when `cancel` is cancelled.
pub async fn plan(
  selection: Selection,
  image: Option<&str>,
  cancel: &CancellationToken,
) -> Result<BootstrapPlan, String> {
  let mut plan = BootstrapPlan::default();
  if selection.is_empty() {
    return Ok(plan);
  }
  let image_tag = tag_to_read(image)?;
  let (host_os, host_arch) = (HostOs::current(), HostArch::current());
  let (main_manifest, sys_img_manifest) = tokio::select! {
    biased;
    () = cancel.cancelled() => return Err(installer::CANCELLED.to_string()),
    manifests = fetch_bootstrap_manifests(selection, &image_tag) => manifests?,
  };

  if let Some(main) = &main_manifest {
    // Refuse plainly instead of failing opaquely mid-download. Verified against
    // the live manifest: there is no linux/aarch64 emulator archive at all, and
    // the Linux platform-tools archive is x86-64 only.
    let support = evaluate_host_support(&main.packages, host_os, host_arch);
    if !support.is_supported() {
      return Err(support.blockers.join(" "));
    }
    for warning in &support.warnings {
      log::warn!("host preflight: {warning}");
    }
    for (wanted, path, role) in [
      (
        selection.platform_tools,
        "platform-tools",
        PackageRole::PlatformTools,
      ),
      (selection.emulator, "emulator", PackageRole::Emulator),
    ] {
      if !wanted {
        continue;
      }
      let package = find_package(&main.packages, path)
        .ok_or_else(|| format!("{path} not found in manifest"))?
        .clone();
      let license = license_for(main, &package);
      plan.planned.push((package, license, role));
    }
  }
  if let Some(sys_img) = &sys_img_manifest {
    let package = chosen_system_image(&sys_img.packages, image)?;
    let license = license_for(sys_img, &package);
    plan
      .planned
      .push((package, license, PackageRole::SystemImage));
  }
  Ok(plan)
}

/// Install a plan's packages concurrently.
///
/// Emits `package-progress` per package. Package downloads are cancelled
/// through [`cancel_bootstrap`].
pub async fn install(
  app: &AppHandle,
  plan: BootstrapPlan,
  licenses: LicensePolicy,
  cancel: &CancellationToken,
) -> Result<BootstrapOutcome, String> {
  let sdk_root = paths::sdk_dir();
  std::fs::create_dir_all(&sdk_root).map_err(|e| format!("create sdk dir: {e}"))?;
  let mut outcome = BootstrapOutcome {
    sdk_root: sdk_root.clone(),
    system_image: plan.system_image(),
    ..BootstrapOutcome::default()
  };
  let planned = plan.with_licenses();
  if planned.is_empty() {
    return Ok(outcome);
  }
  settle_licenses(&sdk_root, &planned, licenses)?;
  check_cancelled(cancel)?;

  let (host_os, host_arch) = (HostOs::current(), HostArch::current());
  let mut futures = Vec::with_capacity(planned.len());
  let mut package_paths = Vec::with_capacity(planned.len());
  for (package, license) in planned {
    let path = package.path.clone();
    let package_cancel: CancellationToken = installer::begin_install(&path);
    track_package(&path);
    if cancel.is_cancelled() {
      package_cancel.cancel();
    }
    let ctx = InstallContext::new(app.clone(), package_cancel);
    package_paths.push(path);
    futures.push(install_one(
      sdk_root.clone(),
      package,
      license,
      host_os,
      host_arch,
      ctx,
    ));
  }

  // join_all, not try_join!: a failure in one download must not abandon the
  // others.
  let outcomes = futures_util::future::join_all(futures).await;
  for path in &package_paths {
    installer::end_install(path);
  }
  combine_install_results(package_paths.iter().cloned().zip(outcomes).collect())?;
  outcome.installed = package_paths;
  Ok(outcome)
}

/// The package paths the frontend pre-renders as placeholder rows while a
/// bootstrap runs — they're the keys it expects to receive `package-progress`
/// events for, so it can show the in-flight set even before the first byte
/// arrives.
///
/// The image is read from the last cached system-image manifest, so the row
/// names the image the bootstrap will actually pick. With no cache yet it
/// falls back to the constant.
pub fn bootstrap_packages_to_install() -> Vec<String> {
  let image = repository::cached_manifest_for_tag(DEFAULT_SYSTEM_IMAGE_TAG)
    .map(|manifest| choose_system_image_path(&manifest.packages))
    .unwrap_or_else(default_system_image_path);
  vec!["platform-tools".to_string(), "emulator".to_string(), image]
}

/// Cancel the running bootstrap or setup: its own stage checks, and every
/// package it has started. Returns how many things were told to stop.
pub fn cancel_bootstrap() -> usize {
  let (token, mut packages) =
    with_session(|session| (session.token.clone(), session.packages.clone()));
  let mut stopped = 0;
  if let Some(token) = token {
    token.cancel();
    stopped += 1;
  }
  // The fixed rows too, for a bootstrap started before this session tracking
  // existed or whose image row the frontend named from the cache.
  for path in bootstrap_packages_to_install() {
    if !packages.contains(&path) {
      packages.push(path);
    }
  }
  stopped
    + packages
      .iter()
      .filter(|path| installer::cancel_install(path))
      .count()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::sdk::repository::{Archive, ChecksumKind, Revision};

  #[test]
  fn default_abi_matches_host_arch() {
    let abi = pick_default_abi();
    assert!(abi == "arm64-v8a" || abi == "x86_64");
    #[cfg(target_arch = "aarch64")]
    assert_eq!(abi, "arm64-v8a");
    #[cfg(target_arch = "x86_64")]
    assert_eq!(abi, "x86_64");
  }

  #[test]
  fn default_system_image_path_well_formed() {
    let path = default_system_image_path();
    assert!(path.starts_with("system-images;android-"));
    assert_eq!(path.split(';').count(), 4);
  }

  #[test]
  fn the_default_image_tag_is_in_the_tag_table() {
    // A default that the tag table cannot resolve would make first run fail
    // with a 404 dressed up as a network error.
    assert!(
      crate::sdk::tags::manifest_dir_for_path_tag(DEFAULT_SYSTEM_IMAGE_TAG).is_some(),
      "{DEFAULT_SYSTEM_IMAGE_TAG} is not in the tag table"
    );
  }

  fn pkg(path: &str) -> Package {
    Package {
      path: path.to_string(),
      display_name: path.to_string(),
      channel_id: "channel-0".to_string(),
      revision: Revision::default(),
      license_id: None,
      archives: Vec::new(),
    }
  }

  fn pkg_with_archive(path: &str, host_os: HostOs, host_arch: Option<HostArch>) -> Package {
    Package {
      archives: vec![Archive {
        url: "https://example.test/a.zip".to_string(),
        size: 10,
        checksum: "a".repeat(40),
        checksum_type: ChecksumKind::Sha1,
        host_os: Some(host_os),
        host_arch,
      }],
      ..pkg(path)
    }
  }

  /// Resolve the three packages a full bootstrap needs from the two manifests.
  fn pick_bootstrap_packages(
    main: &[Package],
    sys_img: &[Package],
  ) -> Result<(Package, Package, Package), String> {
    let pt = find_package(main, "platform-tools")
      .ok_or("platform-tools not found in manifest")?
      .clone();
    let emu = find_package(main, "emulator")
      .ok_or("emulator not found in manifest")?
      .clone();
    Ok((pt, emu, pick_system_image(sys_img)?))
  }

  fn image(level: &str, tag: &str, abi: &str) -> Package {
    pkg_with_archive(
      &format!("system-images;android-{level};{tag};{abi}"),
      HostOs::Macos,
      None,
    )
  }

  /// The live `google_apis` manifest of 2026-10-23, reduced to the shapes that
  /// matter: every one of these is on `channel-0`.
  fn live_like_manifest() -> Vec<Package> {
    let mut packages = Vec::new();
    for level in [
      "canary-20261007",
      "37.2",
      "37.2-beta3",
      "37.0",
      "36.1",
      "36-ext19",
      "35-ext15",
      "CANARY",
      "36",
      "35",
      "34",
      "33",
    ] {
      packages.push(image(level, "google_apis", "arm64-v8a"));
      packages.push(image(level, "google_apis", "x86_64"));
      packages.push(image(level, "google_apis_ps16k", "arm64-v8a"));
    }
    // A newer plain level that exists only for another tag must not win.
    packages.push(image("38", "google_apis_playstore", "arm64-v8a"));
    packages
  }

  #[test]
  fn the_newest_stable_google_apis_image_is_chosen() {
    let packages = live_like_manifest();
    let (api, package) = newest_stable_image(
      &packages,
      "google_apis",
      "arm64-v8a",
      HostOs::Macos,
      HostArch::Aarch64,
    )
    .expect("an image");
    assert_eq!(api, 36);
    assert_eq!(
      package.path,
      "system-images;android-36;google_apis;arm64-v8a"
    );

    let (api, package) = newest_stable_image(
      &packages,
      "google_apis",
      "x86_64",
      HostOs::Macos,
      HostArch::X64,
    )
    .expect("an image");
    assert_eq!(api, 36);
    assert!(package.path.ends_with(";x86_64"));
  }

  #[test]
  fn a_named_image_is_read_from_the_manifest_of_its_tag() {
    assert_eq!(tag_to_read(None), Ok(DEFAULT_SYSTEM_IMAGE_TAG.to_string()));
    assert_eq!(
      tag_to_read(Some("system-images;android-36;default;x86_64")),
      Ok("default".to_string())
    );
    for wrong in ["system-images;android-36;android-tv;x86_64", "android-36"] {
      let error = tag_to_read(Some(wrong)).expect_err("no phone");
      assert!(error.starts_with(wrong), "{error}");
    }
  }

  #[test]
  fn a_phone_boots_each_phone_tag_of_its_own_processor() {
    let fits = |level: &str, tag: &str, abi: &str| {
      boots_a_phone(
        &image(level, tag, abi),
        "x86_64",
        HostOs::Macos,
        HostArch::X64,
      )
    };
    assert!(fits("36", "default", "x86_64"));
    assert!(fits("36.1", "google_apis_playstore", "x86_64"));
    assert!(!fits("36", "default", "arm64-v8a"));
    assert!(!fits("36", "android-wear", "x86_64"));
    assert!(!fits("CANARY", "google_apis", "x86_64"));
  }

  #[test]
  fn previews_extensions_dotted_and_codename_levels_are_never_chosen() {
    for level in [
      "37.2-beta3",
      "37.0",
      "36.1",
      "35-ext15",
      "CANARY",
      "canary-20261007",
    ] {
      let packages = vec![image(level, "google_apis", "arm64-v8a")];
      assert!(
        newest_stable_image(
          &packages,
          "google_apis",
          "arm64-v8a",
          HostOs::Macos,
          HostArch::Aarch64
        )
        .is_none(),
        "{level} is not a stable, device-creatable level"
      );
    }
  }

  #[test]
  fn an_image_with_no_archive_for_this_host_is_skipped() {
    let packages = vec![
      pkg_with_archive(
        "system-images;android-36;google_apis;arm64-v8a",
        HostOs::Windows,
        None,
      ),
      image("35", "google_apis", "arm64-v8a"),
    ];
    let (api, _) = newest_stable_image(
      &packages,
      "google_apis",
      "arm64-v8a",
      HostOs::Macos,
      HostArch::Aarch64,
    )
    .expect("an image");
    assert_eq!(api, 35);
  }

  #[test]
  fn an_empty_manifest_falls_back_to_the_old_constant() {
    assert_eq!(choose_system_image_path(&[]), default_system_image_path());
    assert!(default_system_image_path().contains(";android-34;google_apis;"));
  }

  #[test]
  fn an_api_level_past_a_u8_is_not_creatable() {
    assert_eq!(stable_api(&ApiLevel::from_number(36)), Some(36));
    assert_eq!(stable_api(&ApiLevel::from_number(256)), None);
  }

  fn licensed(path: &str, id: &str, text: &str) -> (Package, Option<License>) {
    (
      Package {
        license_id: Some(id.to_string()),
        ..pkg(path)
      },
      Some(License {
        id: id.to_string(),
        license_type: "text".to_string(),
        text: text.to_string(),
      }),
    )
  }

  #[test]
  fn nothing_licence_gated_is_downloaded_without_acceptance() {
    let sdk = tempfile::tempdir().expect("tempdir");
    let planned = vec![
      licensed("platform-tools", "android-sdk-license", "Terms\n"),
      licensed("emulator", "android-sdk-license", "Terms\n"),
      licensed(
        "system-images;android-36;google_apis;arm64-v8a",
        "android-sdk-arm-dbt-license",
        "ARM terms\n",
      ),
      (pkg("unlicensed"), None),
    ];

    let error = settle_licenses(sdk.path(), &planned, LicensePolicy::RequireAccepted)
      .expect_err("must refuse");
    assert!(error.contains("android-sdk-license"), "{error}");
    assert!(error.contains("android-sdk-arm-dbt-license"), "{error}");
    assert!(!error.contains("unlicensed"), "{error}");
    assert!(
      !sdk.path().join(licenses::LICENSES_DIR).exists(),
      "a refusal must not record anything"
    );
    assert_eq!(
      unaccepted_licenses(sdk.path(), &planned),
      vec!["android-sdk-license", "android-sdk-arm-dbt-license"]
    );
  }

  #[test]
  fn accepting_records_every_licence_and_then_the_gate_passes() {
    let sdk = tempfile::tempdir().expect("tempdir");
    let planned = vec![
      licensed("platform-tools", "android-sdk-license", "Terms\n"),
      licensed(
        "system-images;android-36;google_apis;arm64-v8a",
        "android-sdk-arm-dbt-license",
        "ARM terms\n",
      ),
    ];
    settle_licenses(sdk.path(), &planned, LicensePolicy::Accept).expect("accept");
    assert!(sdk.path().join("licenses/android-sdk-license").is_file());
    assert!(
      sdk
        .path()
        .join("licenses/android-sdk-arm-dbt-license")
        .is_file()
    );
    settle_licenses(sdk.path(), &planned, LicensePolicy::RequireAccepted).expect("now accepted");
    assert!(unaccepted_licenses(sdk.path(), &planned).is_empty());
  }

  #[test]
  fn record_only_neither_gates_nor_writes() {
    let sdk = tempfile::tempdir().expect("tempdir");
    let planned = vec![licensed("platform-tools", "android-sdk-license", "Terms\n")];
    settle_licenses(sdk.path(), &planned, LicensePolicy::RecordOnly).expect("ok");
    assert!(!sdk.path().join(licenses::LICENSES_DIR).exists());
  }

  #[test]
  fn overlapping_runs_share_one_cancel_and_a_new_run_starts_fresh() {
    let first = SessionGuard::begin();
    let second = SessionGuard::begin();
    first.token().cancel();
    assert!(check_cancelled(&second.token()).is_err());
    assert!(installer::is_cancellation(
      &check_cancelled(&second.token()).expect_err("cancelled")
    ));
    // A run that begins after a cancel is not born cancelled.
    let third = SessionGuard::begin();
    assert!(!third.token().is_cancelled());
    drop((first, second, third));
    let fourth = SessionGuard::begin();
    assert!(!fourth.token().is_cancelled());
  }

  #[test]
  fn selection_knows_which_manifests_it_needs() {
    assert!(Selection::ALL.needs_main_manifest());
    let image_only = Selection {
      platform_tools: false,
      emulator: false,
      system_image: true,
    };
    assert!(!image_only.needs_main_manifest());
    assert!(!image_only.is_empty());
    assert!(
      Selection {
        platform_tools: false,
        emulator: false,
        system_image: false
      }
      .is_empty()
    );
  }

  #[test]
  fn find_package_returns_match() {
    let pkgs = vec![pkg("platform-tools")];
    assert!(find_package(&pkgs, "platform-tools").is_some());
    assert!(find_package(&pkgs, "emulator").is_none());
  }

  #[test]
  fn pick_bootstrap_packages_finds_all_three() {
    let main = vec![pkg("platform-tools"), pkg("emulator"), pkg("noise")];
    let target = default_system_image_path();
    let sys = vec![pkg(&target), pkg("system-images;android-99;default;x86_64")];
    let (pt, emu, sys_img) = pick_bootstrap_packages(&main, &sys).expect("ok");
    assert_eq!(pt.path, "platform-tools");
    assert_eq!(emu.path, "emulator");
    assert_eq!(sys_img.path, target);
  }

  #[test]
  fn pick_bootstrap_packages_errors_on_missing_platform_tools() {
    let main = vec![pkg("emulator")];
    let sys = vec![pkg(&default_system_image_path())];
    let err = pick_bootstrap_packages(&main, &sys).expect_err("must error");
    assert!(err.contains("platform-tools"));
  }

  #[test]
  fn pick_bootstrap_packages_errors_on_missing_system_image() {
    let main = vec![pkg("platform-tools"), pkg("emulator")];
    let sys = vec![pkg("system-images;android-99;default;x86_64")];
    let err = pick_bootstrap_packages(&main, &sys).expect_err("must error");
    assert!(err.contains("system-images"));
  }

  #[test]
  fn bootstrap_packages_to_install_lists_the_three_we_expect() {
    let pkgs = bootstrap_packages_to_install();
    assert_eq!(pkgs.len(), 3);
    assert!(pkgs.contains(&"platform-tools".to_string()));
    assert!(pkgs.contains(&"emulator".to_string()));
    assert!(pkgs.iter().any(|p| p.starts_with("system-images;android-")));
  }

  #[test]
  fn license_for_resolves_a_referenced_body() {
    let manifest = Manifest {
      packages: Vec::new(),
      licenses: vec![License {
        id: "android-sdk-license".to_string(),
        license_type: "text".to_string(),
        text: "Terms\n".to_string(),
      }],
    };
    let mut package = pkg("platform-tools");
    assert!(license_for(&manifest, &package).is_none());
    package.license_id = Some("android-sdk-license".to_string());
    assert_eq!(
      license_for(&manifest, &package).expect("licence").text,
      "Terms\n"
    );
    package.license_id = Some("no-such-license".to_string());
    assert!(license_for(&manifest, &package).is_none());
  }

  // -- install result combination ------------------------------------------

  #[test]
  fn all_successful_installs_combine_to_ok() {
    assert!(
      combine_install_results(vec![
        ("platform-tools".to_string(), Ok(())),
        ("emulator".to_string(), Ok(())),
      ])
      .is_ok()
    );
  }

  #[test]
  fn every_failure_is_reported_not_just_the_first() {
    // With try_join! the second failure was never even observed, because the
    // future was dropped the moment the first one returned.
    let error = combine_install_results(vec![
      ("platform-tools".to_string(), Err("reset".to_string())),
      ("emulator".to_string(), Ok(())),
      (
        "system-images;android-34;google_apis;arm64-v8a".to_string(),
        Err("disk full".to_string()),
      ),
    ])
    .expect_err("must fail");
    assert!(error.contains("platform-tools: reset"), "{error}");
    assert!(error.contains("disk full"), "{error}");
    assert!(!error.contains("emulator:"), "{error}");
  }

  #[test]
  fn a_lone_cancellation_reports_as_a_cancellation() {
    let error = combine_install_results(vec![
      ("emulator".to_string(), Ok(())),
      (
        "platform-tools".to_string(),
        Err(installer::CANCELLED.to_string()),
      ),
    ])
    .expect_err("must fail");
    assert!(installer::is_cancellation(&error), "{error}");
  }

  #[test]
  fn a_cancellation_alongside_a_real_failure_reports_both() {
    let error = combine_install_results(vec![
      (
        "platform-tools".to_string(),
        Err(installer::CANCELLED.to_string()),
      ),
      ("emulator".to_string(), Err("disk full".to_string())),
    ])
    .expect_err("must fail");
    assert!(!installer::is_cancellation(&error));
    assert!(error.contains("disk full"), "{error}");
  }

  // -- host preflight ------------------------------------------------------

  #[test]
  fn bootstrap_refuses_arm64_linux_with_a_plain_message() {
    let main = vec![
      pkg_with_archive("emulator", HostOs::Linux, Some(HostArch::X64)),
      pkg_with_archive("platform-tools", HostOs::Linux, None),
    ];
    let support = evaluate_host_support(&main, HostOs::Linux, HostArch::Aarch64);
    assert!(!support.is_supported());
    let message = support.blockers.join(" ");
    assert!(
      message.contains("no Android emulator for Linux arm64"),
      "{message}"
    );
    assert!(message.contains("adb"), "{message}");
  }

  #[test]
  fn bootstrap_accepts_a_published_host() {
    let main = vec![
      pkg_with_archive("emulator", HostOs::Macos, Some(HostArch::Aarch64)),
      pkg_with_archive("platform-tools", HostOs::Macos, None),
    ];
    let support = evaluate_host_support(&main, HostOs::Macos, HostArch::Aarch64);
    assert!(support.is_supported(), "{:?}", support.blockers);
    assert!(support.warnings.is_empty());
  }
}
