//! One-call, idempotent first-run setup.
//!
//! `auto_setup_cmd` takes a machine from nothing to one bootable device: it
//! checks the host, installs the managed SDK when it is missing, installs a
//! system image when there is none a device can use, and creates one default
//! device when the fleet is empty. Nothing here looks at Android Studio, a
//! system SDK or `~/.android`; everything lands under EmuFleet's data root.
//!
//! It is safe to call on every launch. When the SDK, an image and at least one
//! device are already there it does no network or disk work beyond a few
//! `stat` calls and returns at once.
//!
//! Progress is reported twice. `setup-stage` carries one [`SetupStageEvent`]
//! per step; the `downloading` step names the packages it installs, so the UI
//! draws each part from that package's own `package-progress` events.
//! `cancel_bootstrap_cmd` cancels a running setup, its manifest read included.
//! `setup_status_cmd` tells a screen that opens later what is running.

use crate::catalog::{self, DevicePreset, FormFactor};
use crate::commands::device::{CreateDeviceArgs, create_and_record};
use crate::device::DeviceStore;
use crate::sdk::api_level::ApiLevel;
use crate::sdk::bootstrap::{
  self, DEFAULT_SYSTEM_IMAGE_TAG, ImageChoice, LicensePolicy, PlannedPackage, Selection,
  SessionGuard,
};
use crate::sdk::detect::{self, SdkReadiness};
use crate::sdk::installer::{self, CancellationToken};
use crate::sdk::licenses::{self, LicenseStatus};
use crate::sdk::repository::{HostArch, HostOs};
use crate::sdk::{host_ready, unpack};
use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};

/// The event every setup step is announced on.
pub const SETUP_STAGE_EVENT: &str = "setup-stage";

/// Tags a phone preset can boot, best first. TV, Wear, Automotive, XR and the
/// 16 KB page-size images are left out: a phone profile on any of them is not
/// the device a first-run user expects.
const PHONE_TAGS: &[&str] = &["google_apis", "google_apis_playstore", "default"];

/// The license of the platform tools, the emulator and the Google images.
const MAIN_LICENSE_ID: &str = "android-sdk-license";

/// Used when the catalogue has no Google phone at all.
const FALLBACK_PRESET_ID: &str = "google-pixel-9-2024";

/// One step of a setup run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupStage {
  /// The host checks and the manifest read.
  CheckingHost,
  /// The planned packages download and unpack, all at once.
  Downloading,
  CreatingDevice,
  Ready,
  Failed,
}

/// Payload of [`SETUP_STAGE_EVENT`].
#[derive(Debug, Clone, Serialize)]
pub struct SetupStageEvent {
  pub stage: SetupStage,
  pub message: String,
  /// For `downloading`: the packages this run installs. Empty for every other
  /// stage, and for a run that has nothing to download.
  pub packages: Vec<PlannedPackage>,
  /// For `failed`: why, so the screen can offer the fix. `None` otherwise.
  pub failure: Option<SetupFailure>,
}

/// What stopped a setup run. The screen picks its fix from this.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
  /// The CPU has no hardware virtualization, or it is turned off.
  NoAcceleration,
  /// The emulator has no build for this OS and CPU.
  UnsupportedHost,
  /// The disk cannot hold the downloads and what they unpack to.
  DiskSpace,
  /// Google's package list could not be read: offline, or the server is down.
  Network,
  /// A download or an unpack stopped part way. A retry resumes it.
  Download,
  /// The first device could not be made.
  Device,
  Cancelled,
  Other,
}

/// A failed run: the kind, the sentence for the user and, for a disk
/// failure, the sizes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SetupFailure {
  pub kind: FailureKind,
  pub message: String,
  pub needed_bytes: Option<u64>,
  pub free_bytes: Option<u64>,
}

impl SetupFailure {
  /// A failure of `kind`, or a cancellation when `message` is one. Pure.
  pub fn new(kind: FailureKind, message: impl Into<String>) -> Self {
    let message = message.into();
    let kind = if installer::is_cancellation(&message) {
      FailureKind::Cancelled
    } else {
      kind
    };
    Self {
      kind,
      message,
      needed_bytes: None,
      free_bytes: None,
    }
  }

  fn of(kind: FailureKind) -> impl FnOnce(String) -> Self {
    move |message| Self::new(kind, message)
  }
}

/// The host check's blockers as one failure, or `None` when nothing blocks.
/// Pure.
pub fn host_failure(readiness: &host_ready::Readiness) -> Option<SetupFailure> {
  if readiness.blockers.is_empty() {
    return None;
  }
  let kind = if readiness.no_acceleration {
    FailureKind::NoAcceleration
  } else {
    FailureKind::UnsupportedHost
  };
  Some(SetupFailure::new(kind, readiness.blockers.join(" ")))
}

/// The disk check for `download_bytes` at `sdk_root`, as a failure with the
/// sizes.
fn disk_failure(sdk_root: &Path, download_bytes: u64) -> Option<SetupFailure> {
  if download_bytes == 0 {
    return None;
  }
  let free = installer::free_space_bytes(sdk_root);
  host_ready::disk_note(free, download_bytes)
    .err()
    .map(|message| SetupFailure {
      kind: FailureKind::DiskSpace,
      message,
      needed_bytes: Some(installer::required_free_bytes(download_bytes, false)),
      free_bytes: free,
    })
}

/// What a setup run found and did.
#[derive(Debug, Clone, Default, Serialize)]
pub struct SetupSummary {
  /// The managed SDK root. Always under EmuFleet's data root.
  pub sdk_path: String,
  /// Package paths this call downloaded. Empty when everything was there.
  pub installed_packages: Vec<String>,
  /// The image a new device would use, e.g.
  /// `system-images;android-36;google_apis;arm64-v8a`. `None` only when no
  /// usable image could be found or installed.
  pub image: Option<String>,
  /// True when this call installed that image.
  pub image_installed: bool,
  /// The device this call created, when the fleet was empty.
  pub created_device_id: Option<String>,
  /// Devices in the fleet after this call.
  pub device_count: usize,
  /// Host problems worth showing; none of them stopped the setup.
  pub warnings: Vec<String>,
}

/// An installed image a phone preset can boot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledImage {
  pub api: ApiLevel,
  pub tag: String,
  pub abi: String,
}

impl InstalledImage {
  pub fn package(&self) -> String {
    format!(
      "system-images;{};{};{}",
      self.api.dir_name(),
      self.tag,
      self.abi
    )
  }

  /// Parse a package path the bootstrap installed.
  fn from_package(path: &str) -> Option<Self> {
    let (api, tag, abi) = crate::sdk::manager::parse_system_image_package(path)?;
    api.major_u16()?;
    Some(Self { api, tag, abi })
  }
}

/// What a run still has to do. Pure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetupPlan {
  pub selection: Selection,
  pub create_device: bool,
}

impl SetupPlan {
  pub fn is_noop(self) -> bool {
    self.selection.is_empty() && !self.create_device
  }
}

/// Decide the work from what is on disk. A missing image is only installed
/// when a device has to be created from it: a user who already has devices
/// and removed every image chose that.
pub fn plan(readiness: SdkReadiness, has_image: bool, device_count: usize) -> SetupPlan {
  let create_device = device_count == 0;
  SetupPlan {
    selection: Selection {
      platform_tools: !readiness.has_adb,
      emulator: !readiness.has_emulator,
      system_image: create_device && !has_image,
    },
    create_device,
  }
}

/// The best installed image for a phone: newest plain API level first, then
/// the tag order of [`PHONE_TAGS`]. A dotted, extension or preview level is
/// used only when no plain one is there. Pure.
pub fn pick_default_image(images: &[InstalledImage]) -> Option<&InstalledImage> {
  images
    .iter()
    .filter_map(|image| {
      let rank = PHONE_TAGS.iter().position(|tag| *tag == image.tag)?;
      Some((image, rank))
    })
    .max_by(|(a, a_rank), (b, b_rank)| {
      (a.api.is_plain_integer() && !a.api.is_preview())
        .cmp(&(b.api.is_plain_integer() && !b.api.is_preview()))
        .then(a.api.cmp(&b.api))
        .then(b_rank.cmp(a_rank))
    })
    .map(|(image, _)| image)
}

/// Every installed image under `sdk` for `abi` with an API number and a
/// `system.img`. Staging and backup directories of an install are not images.
fn installed_images(sdk: &Path, abi: &str) -> Vec<InstalledImage> {
  let Ok(levels) = std::fs::read_dir(sdk.join("system-images")) else {
    return Vec::new();
  };
  let mut images = Vec::new();
  for level in levels.flatten() {
    let name = level.file_name().to_string_lossy().into_owned();
    let Some(api) = ApiLevel::from_dir_name(&name).filter(|level| level.major_u16().is_some())
    else {
      continue;
    };
    let Ok(tags) = std::fs::read_dir(level.path()) else {
      continue;
    };
    for tag in tags.flatten() {
      let tag_name = tag.file_name().to_string_lossy().into_owned();
      if unpack::is_hidden(&tag_name) {
        continue;
      }
      if tag.path().join(abi).join("system.img").is_file() {
        images.push(InstalledImage {
          api: api.clone(),
          tag: tag_name,
          abi: abi.to_string(),
        });
      }
    }
  }
  images
}

/// The preset a first device uses: the newest Google phone, base model. Pure.
pub fn default_preset(presets: &[DevicePreset]) -> Option<&DevicePreset> {
  presets
    .iter()
    .filter(|preset| preset.brand == "google" && preset.form_factor == FormFactor::Phone)
    // Newest year wins; within a year the shortest name is the base model
    // ("Pixel 10" over "Pixel 10 Pro XL").
    .max_by(|a, b| {
      a.year
        .cmp(&b.year)
        .then(b.display_name.len().cmp(&a.display_name.len()))
    })
}

/// "Google Pixel 10 (2025)" becomes "Pixel 10".
fn device_name(preset: &DevicePreset) -> String {
  let name = preset.display_name.as_str();
  let name = name
    .strip_suffix(&format!(" ({})", preset.year))
    .unwrap_or(name);
  name.strip_prefix("Google ").unwrap_or(name).to_string()
}

/// Make sure the managed adb key pair exists, off the async runtime.
async fn ensure_adb_key(sdk_root: &Path) -> Result<(), String> {
  let sdk = sdk_root.to_path_buf();
  tauri::async_runtime::spawn_blocking(move || crate::adb::ensure_host_key(&sdk))
    .await
    .map_err(|e| format!("adb key task: {e}"))?
    .map(|_| ())
    .map_err(|error| format!("No adb key could be made yet: {error}"))
}

/// The last event, for a screen that opens while a run is going.
fn last_event() -> &'static Mutex<Option<SetupStageEvent>> {
  static LAST: Mutex<Option<SetupStageEvent>> = Mutex::new(None);
  &LAST
}

fn emit_event(app: &AppHandle, event: SetupStageEvent) {
  if let Ok(mut last) = last_event().lock() {
    *last = Some(event.clone());
  }
  let _ = app.emit(SETUP_STAGE_EVENT, event);
}

fn emit(app: &AppHandle, stage: SetupStage, message: impl Into<String>) {
  emit_event(
    app,
    SetupStageEvent {
      stage,
      message: message.into(),
      packages: Vec::new(),
      failure: None,
    },
  );
}

/// One setup at a time. A second call waits for the first, then finds
/// everything in place and returns at once.
fn setup_lock() -> &'static tokio::sync::Mutex<()> {
  static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
  &LOCK
}

/// Whether a setup runs now, and the last step it announced.
#[derive(Debug, Clone, Serialize)]
pub struct SetupStatus {
  pub running: bool,
  pub last: Option<SetupStageEvent>,
}

/// What is running. A screen that opens during a run, or after a window
/// reload, adopts the run from this instead of offering to start a second.
#[tauri::command]
pub fn setup_status_cmd() -> SetupStatus {
  SetupStatus {
    running: setup_lock().try_lock().is_err(),
    last: last_event().lock().ok().and_then(|last| last.clone()),
  }
}

/// What the setup API and `emufleet check` say.
#[derive(Debug, Clone, Serialize)]
pub struct SetupState {
  /// The emulator, adb and an image are installed, and there is a device.
  pub ready: bool,
  /// The parts that are missing: `emulator`, `platform_tools`,
  /// `system_image`, `device`.
  pub needs: Vec<&'static str>,
  /// Google's Android SDK license was accepted on this computer before.
  pub licenses_accepted: bool,
  pub running: bool,
  /// The last step of the run, also after it ended.
  pub last: Option<SetupStageEvent>,
  /// The size of the running download, and how much of it is there.
  pub download_bytes: u64,
  pub downloaded_bytes: u64,
}

/// The parts a plan still has to add. Pure.
fn needs(plan: SetupPlan) -> Vec<&'static str> {
  [
    (plan.selection.platform_tools, "platform_tools"),
    (plan.selection.emulator, "emulator"),
    (plan.selection.system_image, "system_image"),
    (plan.create_device, "device"),
  ]
  .into_iter()
  .filter_map(|(missing, name)| missing.then_some(name))
  .collect()
}

pub fn setup_state(devices: &DeviceStore) -> SetupState {
  let status = setup_status_cmd();
  let needs = needs(current_plan(devices).0);
  let packages = status
    .last
    .as_ref()
    .map(|last| last.packages.clone())
    .unwrap_or_default();
  let paths: Vec<String> = packages.iter().map(|p| p.path.clone()).collect();
  SetupState {
    ready: needs.is_empty(),
    needs,
    licenses_accepted: licenses::accepted_hashes(
      &detect::managed_sdk_readiness().0,
      MAIN_LICENSE_ID,
    )
    .is_ok_and(|hashes| !hashes.is_empty()),
    running: status.running,
    download_bytes: packages.iter().map(|p| p.size).sum(),
    downloaded_bytes: installer::downloaded_bytes(&paths),
    last: status.last,
  }
}

/// Start a setup run and return at once. False when one runs already. The
/// lock is taken here, so a state read right after this says `running`.
pub fn start_setup(app: &AppHandle, accept_licenses: bool, image: Option<String>) -> bool {
  let Ok(guard) = setup_lock().try_lock() else {
    return false;
  };
  if let Ok(mut last) = last_event().lock() {
    *last = None;
  }
  let app = app.clone();
  tauri::async_runtime::spawn(async move {
    let devices = app.state::<DeviceStore>();
    // The failure is in the last event.
    let _ = run_locked(&guard, &app, &devices, accept_licenses, image.as_deref()).await;
  });
  true
}

/// What setup would download, before the user agrees to it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct SetupPreview {
  pub packages: Vec<PlannedPackage>,
  /// Sum of the archive sizes.
  pub download_bytes: u64,
  /// The Android versions setup can install. Empty when an image is there.
  pub images: Vec<ImageChoice>,
  /// True when setup will create a first device.
  pub create_device: bool,
  /// Free disk at the SDK root, when the OS reports it.
  pub free_bytes: Option<u64>,
  /// What would stop a run now (no virtualization, a full disk, no network),
  /// found before the user starts one.
  pub blocker: Option<SetupFailure>,
}

/// What the machine still needs, from disk only.
fn current_plan(devices: &DeviceStore) -> (SetupPlan, Vec<InstalledImage>) {
  let (sdk_root, readiness) = detect::managed_sdk_readiness();
  let images = installed_images(&sdk_root, bootstrap::pick_default_abi());
  let has_image = pick_default_image(&images).is_some();
  (plan(readiness, has_image, devices.list().len()), images)
}

/// The packages and sizes a setup with `image` would download, and the
/// Android versions it offers. Reads the manifests; downloads nothing.
#[tauri::command]
pub async fn setup_preview_cmd(
  devices: State<'_, DeviceStore>,
  image: Option<String>,
) -> Result<SetupPreview, String> {
  let (plan, _) = current_plan(&devices);
  let sdk_root = detect::managed_sdk_readiness().0;
  let readiness = tauri::async_runtime::spawn_blocking(host_ready::check_offline)
    .await
    .map_err(|e| format!("host check task: {e}"))?;
  let free_bytes = installer::free_space_bytes(&sdk_root);
  if let Some(blocker) = host_failure(&readiness) {
    return Ok(SetupPreview {
      create_device: plan.create_device,
      free_bytes,
      blocker: Some(blocker),
      ..SetupPreview::default()
    });
  }
  let cancel = CancellationToken::new();
  let bootstrap_plan = match bootstrap::plan(plan.selection, image.as_deref(), &cancel).await {
    Ok(bootstrap_plan) => bootstrap_plan,
    Err(error) => {
      return Ok(SetupPreview {
        create_device: plan.create_device,
        free_bytes,
        blocker: Some(SetupFailure::new(FailureKind::Network, error)),
        ..SetupPreview::default()
      });
    }
  };
  let images = if plan.selection.system_image {
    crate::sdk::repository::fetch_manifest_for_tag(DEFAULT_SYSTEM_IMAGE_TAG)
      .await
      .map(|manifest| {
        bootstrap::image_choices(
          &manifest.packages,
          bootstrap::pick_default_abi(),
          HostOs::current(),
          HostArch::current(),
        )
      })
      .unwrap_or_default()
  } else {
    Vec::new()
  };
  let download_bytes = bootstrap_plan.download_bytes();
  Ok(SetupPreview {
    download_bytes,
    packages: bootstrap_plan.packages(),
    images,
    create_device: plan.create_device,
    free_bytes,
    blocker: disk_failure(&sdk_root, download_bytes),
  })
}

/// The licences setup asks the user to accept: those of the platform tools,
/// the emulator and the images it offers. Reads two manifests, not all of
/// them.
#[tauri::command]
pub async fn setup_licenses_cmd() -> Result<Vec<LicenseStatus>, String> {
  let main = crate::sdk::repository::fetch_main_manifest().await?;
  let images = crate::sdk::repository::fetch_manifest_for_tag(DEFAULT_SYSTEM_IMAGE_TAG).await?;
  let abi = bootstrap::pick_default_abi();
  let offered: Vec<String> = bootstrap::image_choices(
    &images.packages,
    abi,
    HostOs::current(),
    HostArch::current(),
  )
  .into_iter()
  .map(|choice| choice.package)
  .collect();
  let mut uses = main.uses_license();
  uses.retain(|path, _| path == "platform-tools" || path == "emulator");
  uses.extend(
    images
      .uses_license()
      .into_iter()
      .filter(|(path, _)| offered.contains(path)),
  );
  let mut bodies = main.licenses;
  for license in images.licenses {
    if !bodies.iter().any(|l| l.id == license.id) {
      bodies.push(license);
    }
  }
  bodies.retain(|license| uses.values().any(|id| *id == license.id));
  let root = detect::managed_sdk_readiness().0;
  tokio::task::spawn_blocking(move || licenses::statuses(&root, &bodies, &uses))
    .await
    .map_err(|e| format!("licence scan task: {e}"))
}

/// Bring the machine to one bootable device, doing only what is missing.
///
/// `accept_licenses` is the user's consent to the Android SDK licences the
/// downloads need. With `false`, nothing licence-gated is downloaded unless its
/// licence is already accepted in `<sdk>/licenses/`, and the call fails with
/// the licence ids instead. `image` is the Android version the user chose;
/// `None` takes the newest stable one. Cancel with `cancel_bootstrap_cmd`.
#[tauri::command]
pub async fn auto_setup_cmd(
  app: AppHandle,
  devices: State<'_, DeviceStore>,
  accept_licenses: bool,
  image: Option<String>,
) -> Result<SetupSummary, String> {
  let guard = setup_lock().lock().await;
  run_locked(&guard, &app, &devices, accept_licenses, image.as_deref()).await
}

/// One run, with the lock held, and its last event.
async fn run_locked(
  _one_at_a_time: &tokio::sync::MutexGuard<'_, ()>,
  app: &AppHandle,
  devices: &DeviceStore,
  accept_licenses: bool,
  image: Option<&str>,
) -> Result<SetupSummary, String> {
  let session = SessionGuard::begin();
  let result = run(app, devices, accept_licenses, image, &session.token()).await;
  match result {
    Ok(summary) => {
      emit(
        app,
        SetupStage::Ready,
        match &summary.created_device_id {
          Some(_) => "Your first device is ready.".to_string(),
          None => "Everything is ready.".to_string(),
        },
      );
      Ok(summary)
    }
    Err(failure) => {
      let error = failure.message.clone();
      let message = if failure.kind == FailureKind::Cancelled {
        "Setup was cancelled.".to_string()
      } else {
        error.clone()
      };
      emit_event(
        app,
        SetupStageEvent {
          stage: SetupStage::Failed,
          message,
          packages: Vec::new(),
          failure: Some(failure),
        },
      );
      Err(error)
    }
  }
}

async fn run(
  app: &AppHandle,
  devices: &DeviceStore,
  accept_licenses: bool,
  image: Option<&str>,
  cancel: &CancellationToken,
) -> Result<SetupSummary, SetupFailure> {
  use FailureKind as Kind;
  emit(app, SetupStage::CheckingHost, "Checking this computer");
  let readiness = tauri::async_runtime::spawn_blocking(host_ready::check_offline)
    .await
    .map_err(|e| SetupFailure::new(Kind::Other, format!("host check task: {e}")))?;
  if let Some(failure) = host_failure(&readiness) {
    return Err(failure);
  }
  let mut warnings = readiness.warnings;

  let sdk_root = detect::managed_sdk_readiness().0;
  let (plan, images) = current_plan(devices);
  let mut summary = SetupSummary {
    sdk_path: sdk_root.to_string_lossy().into_owned(),
    image: pick_default_image(&images).map(InstalledImage::package),
    device_count: devices.list().len(),
    ..SetupSummary::default()
  };
  if plan.is_noop() {
    // A fleet set up by an older build has no managed adb key yet. Two `stat`
    // calls when it has one.
    if let Err(error) = ensure_adb_key(&sdk_root).await {
      warnings.push(error);
    }
    summary.warnings = warnings;
    return Ok(summary);
  }
  bootstrap::check_cancelled(cancel).map_err(SetupFailure::of(Kind::Cancelled))?;

  if !plan.selection.is_empty() {
    emit(
      app,
      SetupStage::CheckingHost,
      "Reading the package list from Google",
    );
  }
  let bootstrap_plan = bootstrap::plan(plan.selection, image, cancel)
    .await
    .map_err(SetupFailure::of(Kind::Network))?;
  let root = sdk_root.clone();
  let bytes = bootstrap_plan.download_bytes();
  if let Some(failure) = tauri::async_runtime::spawn_blocking(move || disk_failure(&root, bytes))
    .await
    .map_err(|e| SetupFailure::new(Kind::Other, format!("disk check task: {e}")))?
  {
    return Err(failure);
  }
  bootstrap::check_cancelled(cancel).map_err(SetupFailure::of(Kind::Cancelled))?;

  let packages = bootstrap_plan.packages();
  emit_event(
    app,
    SetupStageEvent {
      stage: SetupStage::Downloading,
      message: if packages.is_empty() {
        "Nothing to download".to_string()
      } else {
        "Downloading".to_string()
      },
      packages,
      failure: None,
    },
  );
  let licenses = if accept_licenses {
    LicensePolicy::Accept
  } else {
    LicensePolicy::RequireAccepted
  };
  let outcome = bootstrap::install(app, bootstrap_plan, licenses, cancel)
    .await
    .map_err(SetupFailure::of(Kind::Download))?;
  summary.installed_packages = outcome.installed;
  if let Some(image) = outcome.system_image {
    summary.image_installed = true;
    summary.image = Some(image);
  }
  bootstrap::check_cancelled(cancel).map_err(SetupFailure::of(Kind::Cancelled))?;

  // The pair the guest will trust, made here rather than on the first boot.
  if let Err(error) = ensure_adb_key(&sdk_root).await {
    warnings.push(error);
  }

  // The emulator's own preflight, now that it is installed. Cached after the
  // first run, and it spawns `emulator-check`, so it runs off the runtime.
  let host = tauri::async_runtime::spawn_blocking(crate::hostcheck::host_capabilities)
    .await
    .map_err(|e| SetupFailure::new(Kind::Other, format!("host check task: {e}")))?;
  for warning in host.warnings {
    if !warnings.contains(&warning) {
      warnings.push(warning);
    }
  }

  if plan.create_device {
    bootstrap::check_cancelled(cancel).map_err(SetupFailure::of(Kind::Cancelled))?;
    let image = summary
      .image
      .as_deref()
      .and_then(InstalledImage::from_package)
      .ok_or_else(|| {
        SetupFailure::new(
          Kind::Device,
          "No system image is installed that a phone can boot.",
        )
      })?;
    let preset = default_preset(&catalog::DEVICE_CATALOG)
      .cloned()
      .or_else(|| catalog::find_preset(FALLBACK_PRESET_ID))
      .ok_or_else(|| {
        SetupFailure::new(Kind::Device, "The device catalogue has no phone to create.")
      })?;
    let name = device_name(&preset);
    emit(
      app,
      SetupStage::CreatingDevice,
      format!("Creating {name} with Android {}", image.api),
    );
    let created = create_and_record(
      CreateDeviceArgs {
        preset_id: preset.id.clone(),
        display_name: name,
        api_level: image.api.clone(),
        abi: image.abi.clone(),
        tag: image.tag.clone(),
      },
      devices,
    )
    .await
    .map_err(SetupFailure::of(Kind::Device))?;
    summary.created_device_id = Some(created.id);
  }

  summary.device_count = devices.list().len();
  summary.warnings = warnings;
  Ok(summary)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn readiness(emulator: bool, adb: bool) -> SdkReadiness {
    SdkReadiness {
      has_emulator: emulator,
      has_adb: adb,
    }
  }

  fn image(api: u32, tag: &str) -> InstalledImage {
    InstalledImage {
      api: ApiLevel::from_number(api),
      tag: tag.to_string(),
      abi: "arm64-v8a".to_string(),
    }
  }

  #[test]
  fn a_complete_machine_needs_nothing() {
    let plan = plan(readiness(true, true), true, 1);
    assert!(plan.is_noop());
  }

  #[test]
  fn an_empty_machine_needs_everything() {
    let plan = plan(readiness(false, false), false, 0);
    assert_eq!(plan.selection, Selection::ALL);
    assert!(plan.create_device);
  }

  #[test]
  fn the_missing_parts_are_named() {
    assert_eq!(
      needs(plan(readiness(false, false), false, 0)),
      ["platform_tools", "emulator", "system_image", "device"]
    );
    assert_eq!(needs(plan(readiness(true, true), true, 0)), ["device"]);
    assert!(needs(plan(readiness(true, true), true, 1)).is_empty());
  }

  #[test]
  fn only_the_missing_parts_are_installed() {
    let plan = plan(readiness(true, false), true, 0);
    assert!(plan.selection.platform_tools);
    assert!(!plan.selection.emulator);
    assert!(!plan.selection.system_image, "an image is already there");
    assert!(plan.create_device);
  }

  #[test]
  fn an_existing_fleet_is_never_given_an_image_or_a_device_it_did_not_ask_for() {
    let plan = plan(readiness(true, true), false, 3);
    assert!(plan.is_noop());
  }

  #[test]
  fn the_newest_phone_image_wins_and_tag_breaks_ties() {
    let images = vec![
      image(34, "google_apis"),
      image(36, "google_apis_playstore"),
      image(36, "google_apis"),
      image(37, "android-tv"),
      image(35, "default"),
    ];
    assert_eq!(pick_default_image(&images), Some(&image(36, "google_apis")));
    assert_eq!(pick_default_image(&[image(33, "android-wear")]), None);
    assert_eq!(pick_default_image(&[]), None);
  }

  #[test]
  fn a_plain_level_wins_over_a_newer_minor_and_a_tv_image_is_no_image() {
    let minor = InstalledImage {
      api: ApiLevel::parse("36.1").expect("level"),
      tag: "google_apis".to_string(),
      abi: "arm64-v8a".to_string(),
    };
    let images = vec![minor.clone(), image(35, "google_apis")];
    assert_eq!(pick_default_image(&images), Some(&image(35, "google_apis")));
    assert_eq!(
      pick_default_image(std::slice::from_ref(&minor)),
      Some(&minor)
    );
    // S17: a TV image is installed, but it is not an image a phone can use, so
    // setup must still install one.
    let tv_only = [image(36, "android-tv")];
    let plan = plan(
      readiness(true, true),
      pick_default_image(&tv_only).is_some(),
      0,
    );
    assert!(plan.selection.system_image);
  }

  #[test]
  fn numbered_images_with_a_system_img_count_as_installed() {
    let sdk = tempfile::tempdir().expect("tempdir");
    for (level, tag, with_system) in [
      ("android-34", "google_apis", true),
      ("android-36.1", "google_apis", true),
      ("android-35-ext15", "google_apis", true),
      ("android-CANARY", "google_apis", true),
      ("android-36", "google_apis", false),
    ] {
      let dir = sdk
        .path()
        .join("system-images")
        .join(level)
        .join(tag)
        .join("arm64-v8a");
      std::fs::create_dir_all(&dir).expect("mkdir");
      if with_system {
        std::fs::write(dir.join("system.img"), b"img").expect("write");
      }
    }
    let found = installed_images(sdk.path(), "arm64-v8a");
    let mut packages: Vec<String> = found.iter().map(InstalledImage::package).collect();
    packages.sort();
    assert_eq!(
      packages,
      vec![
        "system-images;android-34;google_apis;arm64-v8a",
        "system-images;android-35-ext15;google_apis;arm64-v8a",
        "system-images;android-36.1;google_apis;arm64-v8a",
      ]
    );
    assert!(installed_images(sdk.path(), "x86_64").is_empty());
    assert!(installed_images(&sdk.path().join("missing"), "arm64-v8a").is_empty());
  }

  #[test]
  fn an_image_package_round_trips_and_codenames_are_refused() {
    let parsed = InstalledImage::from_package("system-images;android-36;google_apis;arm64-v8a")
      .expect("parsed");
    assert_eq!(parsed, image(36, "google_apis"));
    assert_eq!(
      parsed.package(),
      "system-images;android-36;google_apis;arm64-v8a"
    );
    let dotted = InstalledImage::from_package("system-images;android-37.0;google_apis;x86_64")
      .expect("a dotted level backs a device");
    assert_eq!(
      dotted.package(),
      "system-images;android-37.0;google_apis;x86_64"
    );
    assert!(
      InstalledImage::from_package("system-images;android-CANARY;google_apis;x86_64").is_none()
    );
    assert!(InstalledImage::from_package("emulator").is_none());
  }

  #[test]
  fn the_default_device_is_the_newest_base_pixel_phone() {
    let preset = default_preset(&catalog::DEVICE_CATALOG).expect("a Google phone");
    assert_eq!(preset.brand, "google");
    assert_eq!(preset.form_factor, FormFactor::Phone);
    let newest = catalog::DEVICE_CATALOG
      .iter()
      .filter(|p| p.brand == "google" && p.form_factor == FormFactor::Phone)
      .map(|p| p.year)
      .max()
      .expect("year");
    assert_eq!(preset.year, newest);
    assert!(
      !preset.display_name.contains("Pro"),
      "{}",
      preset.display_name
    );
    assert!(
      !preset.display_name.contains("Fold"),
      "{}",
      preset.display_name
    );
    assert_eq!(device_name(preset), "Pixel 10");
    assert!(catalog::find_preset(FALLBACK_PRESET_ID).is_some());
  }

  #[test]
  fn no_google_phone_means_no_default() {
    let tablets: Vec<DevicePreset> = catalog::DEVICE_CATALOG
      .iter()
      .filter(|p| p.form_factor != FormFactor::Phone)
      .cloned()
      .collect();
    assert!(default_preset(&tablets).is_none());
  }

  #[test]
  fn the_wire_shapes_match_the_typescript_types() {
    let event = serde_json::to_value(SetupStageEvent {
      stage: SetupStage::Downloading,
      message: "m".to_string(),
      packages: vec![PlannedPackage {
        path: "emulator".to_string(),
        role: bootstrap::PackageRole::Emulator,
        size: 3,
      }],
      failure: Some(SetupFailure {
        kind: FailureKind::DiskSpace,
        message: "m".to_string(),
        needed_bytes: Some(9),
        free_bytes: Some(1),
      }),
    })
    .expect("json");
    assert_eq!(event["failure"]["kind"], "disk_space");
    assert_eq!(event["failure"]["needed_bytes"], 9);
    assert_eq!(event["stage"], "downloading");
    assert_eq!(event["packages"][0]["role"], "emulator");
    assert_eq!(event["packages"][0]["size"], 3);
    for (stage, wire) in [
      (SetupStage::CheckingHost, "checking_host"),
      (SetupStage::CreatingDevice, "creating_device"),
      (SetupStage::Ready, "ready"),
      (SetupStage::Failed, "failed"),
    ] {
      assert_eq!(serde_json::to_value(stage).expect("json"), wire);
    }
    let summary = serde_json::to_value(SetupSummary::default()).expect("json");
    for key in [
      "sdk_path",
      "installed_packages",
      "image",
      "image_installed",
      "created_device_id",
      "device_count",
      "warnings",
    ] {
      assert!(summary.get(key).is_some(), "{key} missing");
    }
  }

  #[test]
  fn a_failure_names_its_fix_and_a_cancellation_wins() {
    assert_eq!(
      SetupFailure::new(FailureKind::Download, installer::CANCELLED).kind,
      FailureKind::Cancelled
    );
    assert_eq!(
      SetupFailure::new(FailureKind::Network, "no route to host").kind,
      FailureKind::Network
    );
    let mut readiness = host_ready::Readiness::default();
    assert_eq!(host_failure(&readiness), None);
    readiness.blockers.push("No 32-bit emulator.".to_string());
    assert_eq!(
      host_failure(&readiness).map(|f| f.kind),
      Some(FailureKind::UnsupportedHost)
    );
    readiness.no_acceleration = true;
    assert_eq!(
      host_failure(&readiness).map(|f| f.kind),
      Some(FailureKind::NoAcceleration)
    );
  }

  #[test]
  fn no_run_means_not_running() {
    assert!(!setup_status_cmd().running);
  }

  #[test]
  fn the_default_image_tag_is_the_first_phone_tag() {
    assert_eq!(PHONE_TAGS[0], DEFAULT_SYSTEM_IMAGE_TAG);
  }
}
