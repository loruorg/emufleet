//! One operation, run across a selected set of devices.
//!
//! The rules a batch has to keep, and which shape everything below:
//!
//! - **One failure never stops the rest.** Every device's outcome is captured
//!   as data. There is no `?` anywhere in the per-device path.
//! - **Bounded concurrency.** Twenty emulators starting at once is not
//!   parallelism, it is a machine that stops responding. A permit is taken per
//!   device from a [`tokio::sync::Semaphore`] sized by [`clamp_concurrency`].
//! - **Progress per device.** Each state change is pushed as
//!   [`super::EVENT_BATCH_PROGRESS`], so a list of twenty rows fills in as the
//!   work lands rather than after it.
//! - **A cancel that means it.** Cancelling stops devices that have not started
//!   yet; a device already mid-install finishes rather than being abandoned
//!   half-written.
//! - **A report that names names.** "failed" is not an error message. Every
//!   failed row carries what was attempted, on which device, and what the tool
//!   said.
//!
//! # Preconditions are decided before anything runs
//!
//! [`plan`] is pure and settles every row up front: a device that is not in the
//! catalog, one that is stopped when the operation needs it running, one that
//! is running when the operation needs it stopped, and one asked for twice all
//! become [`ItemState::Skipped`] with a reason, before a single process is
//! spawned. That is what makes a twenty-device batch predictable.

use super::instances::{self, InstanceRole, SnapshotTarget};
use super::{EVENT_BATCH_PROGRESS, FleetError, emit};
use crate::adb::{self, Adb};
use crate::console::{self, Verb};
use crate::device::{Device, DeviceStatus, DeviceStore};
use crate::emulator::EmulatorStore;
use crate::lifecycle::launch;
use crate::sdk;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tauri::AppHandle;
use tokio::sync::Semaphore;

pub use crate::sdk::installer::CancellationToken;

/// How many devices a batch touches at once by default.
///
/// Two: an emulator start is several hundred megabytes of disk and a whole
/// virtual CPU, and the operations that are cheap (a `setprop`) finish so fast
/// that a wider default buys nothing. A caller that knows its machine can ask
/// for more.
pub const DEFAULT_CONCURRENCY: usize = 2;
/// The most devices a batch will touch at once, whatever it is asked for.
pub const MAX_CONCURRENCY: usize = 8;

// ---------------------------------------------------------------------------
// Operations
// ---------------------------------------------------------------------------

/// What a batch does to each device.
///
/// `rename_all` on an enum renames the **variants**; the fields inside a struct
/// variant need `rename_all_fields`, which is why both are here. Without the
/// second one `InstallApk`'s field stays `apk_path` while every other type in
/// this subsystem is camelCase, and the frontend sends a key serde silently
/// rejects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum BatchOperation {
  /// Launch the device's own (writable) instance.
  Start { headless: bool },
  /// Stop the device and every fan-out instance of it.
  Stop,
  /// `avd snapshot save <name>` on the console.
  SnapshotSave { name: String },
  /// `avd snapshot load <name>`.
  SnapshotLoad { name: String },
  /// `avd snapshot del <name>`.
  SnapshotDelete { name: String },
  /// `adb install` of a host APK.
  InstallApk {
    apk_path: String,
    #[serde(default)]
    options: adb::install::InstallOptions,
  },
  /// Reset `/data` to its factory state. See [`wipe_targets`].
  Wipe,
  /// `adb shell setprop <key> <value>`.
  SetProperty { key: String, value: String },
  /// `avd pause`: freeze the VM. See [`crate::vmstate`].
  Pause,
  /// `avd resume`.
  Resume,
}

impl BatchOperation {
  /// A short phrase for the report and the log. Present tense, so it reads as
  /// "could not <label> My Pixel".
  pub fn label(&self) -> &'static str {
    match self {
      Self::Start { .. } => "start",
      Self::Stop => "stop",
      Self::SnapshotSave { .. } => "save a snapshot on",
      Self::SnapshotLoad { .. } => "load a snapshot on",
      Self::SnapshotDelete { .. } => "delete a snapshot on",
      Self::InstallApk { .. } => "install an APK on",
      Self::Wipe => "wipe",
      Self::SetProperty { .. } => "set a property on",
      Self::Pause => "pause",
      Self::Resume => "resume",
    }
  }

  /// The label in the passive, for "X cannot be <this>".
  ///
  /// A separate table rather than `format!("{}ed", label())`, which turns
  /// "wipe" into "wipeed" and "stop" into a single-p misspelling — a small
  /// thing that makes the whole product read as unfinished at exactly the
  /// moment something has already gone wrong.
  pub fn passive_label(&self) -> &'static str {
    match self {
      Self::Start { .. } => "started",
      Self::Stop => "stopped",
      Self::SnapshotSave { .. } => "given a snapshot",
      Self::SnapshotLoad { .. } => "restored from a snapshot",
      Self::SnapshotDelete { .. } => "asked to delete a snapshot",
      Self::InstallApk { .. } => "given an APK",
      Self::Wipe => "reset to factory data",
      Self::SetProperty { .. } => "given a property",
      Self::Pause => "paused",
      Self::Resume => "resumed",
    }
  }

  /// True when the device must already be up.
  pub fn requires_running(&self) -> bool {
    matches!(
      self,
      Self::Stop
        | Self::SnapshotSave { .. }
        | Self::SnapshotLoad { .. }
        | Self::SnapshotDelete { .. }
        | Self::InstallApk { .. }
        | Self::SetProperty { .. }
        | Self::Pause
        | Self::Resume
    )
  }

  /// True when the device must be stopped, because the operation touches the
  /// AVD's files directly.
  pub fn requires_stopped(&self) -> bool {
    matches!(self, Self::Start { .. } | Self::Wipe)
  }

  /// True when the operation needs an Android SDK on this machine.
  pub fn needs_sdk(&self) -> bool {
    !matches!(self, Self::Wipe)
  }

  /// Reject an argument before a single device is touched. Pure.
  pub fn validate(&self) -> Result<(), FleetError> {
    match self {
      Self::Start { .. } | Self::Stop | Self::Wipe | Self::Pause | Self::Resume => Ok(()),
      // The console's own validator refuses path separators and `..` in a
      // snapshot name; this only catches the empty case early so twenty
      // devices are not each told separately.
      Self::SnapshotSave { name } | Self::SnapshotLoad { name } | Self::SnapshotDelete { name } => {
        if name.trim().is_empty() {
          return Err(FleetError::rejected(
            "The snapshot needs a name. Type one and try again.",
          ));
        }
        Ok(())
      }
      Self::InstallApk { apk_path, .. } => {
        if apk_path.trim().is_empty() {
          return Err(FleetError::rejected(
            "Choose an APK file before running the batch.",
          ));
        }
        let path = Path::new(apk_path);
        if !path.is_file() {
          return Err(FleetError::rejected(format!(
            "{apk_path} is not a file that can be installed. Choose an existing .apk and try \
             again."
          )));
        }
        Ok(())
      }
      Self::SetProperty { key, value } => validate_property(key, value),
    }
  }
}

/// Reject a property name or value the device shell would mangle. Pure.
///
/// Verified on a live emulator: `adb -s emulator-5554 shell setprop
/// debug.emufleet.probe 1` exits 0 and `getprop` reads it back, while
/// `setprop ro.product.model Nope` exits **1** and prints
/// `Failed to set property 'ro.product.model' to 'Nope'.` So the device does
/// report its own refusals honestly and there is no need to guess which
/// properties are writable here. What is checked is only what would change the
/// *shape* of the command.
pub fn validate_property(key: &str, value: &str) -> Result<(), FleetError> {
  let key = key.trim();
  if key.is_empty() {
    return Err(FleetError::rejected(
      "The property needs a name, for example debug.hwui.renderer.",
    ));
  }
  if key.starts_with('-') {
    return Err(FleetError::rejected(format!(
      "{key:?} starts with '-', which the device shell would read as an option."
    )));
  }
  if let Some(bad) = key
    .chars()
    .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
  {
    return Err(FleetError::rejected(format!(
      "{key:?} is not a property name: it contains {bad:?}. Property names are letters, digits, \
       dots and underscores."
    )));
  }
  if let Some(bad) = value.chars().find(|c| c.is_control()) {
    return Err(FleetError::rejected(format!(
      "The value contains a control character ({bad:?}), which cannot be sent to the device."
    )));
  }
  Ok(())
}

// ---------------------------------------------------------------------------
// Planning
// ---------------------------------------------------------------------------

/// Where one device in a batch has got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemState {
  /// Queued, waiting for a concurrency permit.
  Pending,
  Running,
  Succeeded,
  Failed,
  /// A precondition ruled it out before anything ran.
  Skipped,
  /// The batch was cancelled before this device's turn came.
  Cancelled,
}

impl ItemState {
  pub fn is_final(self) -> bool {
    !matches!(self, Self::Pending | Self::Running)
  }
}

/// One device's row in a batch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchItem {
  pub device_id: String,
  /// The user's own label, so a report never shows a bare uuid.
  pub display_name: String,
  pub state: ItemState,
  /// Why it ended that way. Always set for `Failed`, `Skipped` and
  /// `Cancelled`.
  pub message: Option<String>,
}

/// Settle every row that can be settled before the work starts. Pure.
///
/// The order of `device_ids` is preserved, because that is the order the user
/// sees in the list they selected from.
pub fn plan(
  catalog: &[Device],
  device_ids: &[String],
  operation: &BatchOperation,
) -> Vec<BatchItem> {
  let by_id: HashMap<&str, &Device> = catalog
    .iter()
    .map(|device| (device.id.as_str(), device))
    .collect();
  let mut seen: Vec<&str> = Vec::with_capacity(device_ids.len());
  let mut items = Vec::with_capacity(device_ids.len());

  for id in device_ids {
    let Some(device) = by_id.get(id.as_str()) else {
      items.push(BatchItem {
        device_id: id.clone(),
        display_name: id.clone(),
        state: ItemState::Skipped,
        message: Some(format!(
          "There is no device with the id {id} in the catalog. It may have been deleted since \
           the list was built."
        )),
      });
      continue;
    };
    if seen.contains(&id.as_str()) {
      items.push(BatchItem {
        device_id: id.clone(),
        display_name: device.display_name.clone(),
        state: ItemState::Skipped,
        message: Some(format!(
          "{} was selected twice; it is only acted on once.",
          device.display_name
        )),
      });
      continue;
    }
    seen.push(id.as_str());

    let state_message = precondition(device, operation);
    items.push(BatchItem {
      device_id: id.clone(),
      display_name: device.display_name.clone(),
      state: if state_message.is_some() {
        ItemState::Skipped
      } else {
        ItemState::Pending
      },
      message: state_message,
    });
  }
  items
}

/// Why this device cannot take this operation, or `None`. Pure.
fn precondition(device: &Device, operation: &BatchOperation) -> Option<String> {
  let active = device.status.is_active();
  if operation.requires_running() && !active {
    return Some(format!(
      "{} is not running, so it cannot be told to {}. Start it first.",
      device.display_name,
      operation.label()
    ));
  }
  if operation.requires_running() && device.port == 0 {
    return Some(format!(
      "{} is marked running but owns no console port, so nothing can reach it. Stop it and \
       start it again.",
      device.display_name
    ));
  }
  if operation.requires_stopped() && active {
    return Some(format!(
      "{} is running, so it cannot be {}. Stop it first.",
      device.display_name,
      operation.passive_label()
    ));
  }
  let snapshot = matches!(
    operation,
    BatchOperation::SnapshotSave { .. }
      | BatchOperation::SnapshotLoad { .. }
      | BatchOperation::SnapshotDelete { .. }
  );
  if snapshot && device.read_only {
    return Some(format!(
      "{} runs read-only beside its fan-out instances, and the emulator has no snapshots in \
       that mode.",
      device.display_name
    ));
  }
  None
}

/// Keep the requested concurrency inside something the machine survives. Pure.
pub fn clamp_concurrency(requested: Option<usize>) -> usize {
  requested
    .filter(|value| *value > 0)
    .unwrap_or(DEFAULT_CONCURRENCY)
    .clamp(1, MAX_CONCURRENCY)
}

/// The outcome of a whole batch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchReport {
  pub batch_id: String,
  /// The operation's label, so a report reads on its own.
  pub operation: String,
  pub total: usize,
  pub succeeded: usize,
  pub failed: usize,
  pub skipped: usize,
  pub cancelled: usize,
  pub items: Vec<BatchItem>,
}

impl BatchReport {
  /// True when at least one device did not do what was asked. A batch where
  /// everything was skipped counts as not fully successful, because nothing
  /// happened.
  pub fn has_problems(&self) -> bool {
    self.failed > 0 || self.skipped > 0 || self.cancelled > 0
  }
}

/// Count the rows up. Pure.
pub fn summarise(batch_id: &str, operation: &BatchOperation, items: Vec<BatchItem>) -> BatchReport {
  let count = |state: ItemState| items.iter().filter(|item| item.state == state).count();
  BatchReport {
    batch_id: batch_id.to_string(),
    operation: operation.label().to_string(),
    total: items.len(),
    succeeded: count(ItemState::Succeeded),
    failed: count(ItemState::Failed) + count(ItemState::Pending) + count(ItemState::Running),
    skipped: count(ItemState::Skipped),
    cancelled: count(ItemState::Cancelled),
    items,
  }
}

/// One device's state change, pushed as [`super::EVENT_BATCH_PROGRESS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchProgress {
  pub batch_id: String,
  pub device_id: String,
  pub display_name: String,
  pub state: ItemState,
  pub message: Option<String>,
  /// How many rows have reached a final state, and out of how many. Reported
  /// rather than counted in the UI, so the two can never disagree.
  pub finished: usize,
  pub total: usize,
}

// ---------------------------------------------------------------------------
// Wipe
// ---------------------------------------------------------------------------

/// The generated files a wipe removes.
///
/// The emulator's own `-wipe-data` is documented as
/// `reset the user data image (copy it from initdata)`, and it is a **launch**
/// flag, so it cannot be applied to an AVD that is not being launched. For a
/// stopped AVD the equivalent is to delete what the emulator generates and keep
/// what it copies from, which is what this list is.
///
/// Removed: the live `/data` image and every copy-on-write overlay.
/// Kept: `userdata.img` (the pristine image `avd_manager` copies out of the
/// system image at creation — the initdata), `config.ini`, and the base
/// `cache.img` / `encryptionkey.img` / `sdcard.img`.
pub const WIPE_FILES: &[&str] = &[
  "userdata-qemu.img",
  "userdata-qemu.img.qcow2",
  "cache.img.qcow2",
  "encryptionkey.img.qcow2",
  "sdcard.img.qcow2",
];

/// Directories a wipe removes.
///
/// `snapshots/` is not optional. A Quickboot snapshot holds the whole guest
/// state, so an AVD whose `/data` was reset but whose snapshot survived boots
/// straight back into the state that was supposed to be gone, and the wipe
/// silently did nothing.
pub const WIPE_DIRS: &[&str] = &["snapshots"];

/// The pristine images a wipe must never touch.
///
/// This is not documentation. [`wipe_targets`] subtracts it from its own
/// result, so a name accidentally added to [`WIPE_FILES`] that also appears
/// here is refused rather than deleted. `userdata.img` in particular is the
/// initdata `avd_manager::create_avd` copied out of the system image; deleting
/// it leaves an AVD with nothing to reset *from*.
pub const WIPE_KEEPS: &[&str] = &[
  "userdata.img",
  "config.ini",
  "cache.img",
  "encryptionkey.img",
  "sdcard.img",
];

/// Which entries of a directory listing a wipe removes. Pure, and the single
/// source of truth [`wipe`] itself uses.
pub fn wipe_targets(entries: &[String]) -> Vec<String> {
  entries
    .iter()
    .filter(|name| !WIPE_KEEPS.iter().any(|keep| keep == *name))
    .filter(|name| {
      WIPE_FILES.iter().any(|target| target == *name) || WIPE_DIRS.iter().any(|dir| dir == *name)
    })
    .cloned()
    .collect()
}

/// Reset an AVD's user data. The caller must have proved the AVD is not open.
pub fn wipe(avd_dir: &Path) -> Result<Vec<PathBuf>, FleetError> {
  let listing = std::fs::read_dir(avd_dir).map_err(|error| {
    FleetError::io(format!(
      "there is no AVD directory at {} to wipe: {error}",
      avd_dir.display()
    ))
  })?;
  let names: Vec<String> = listing
    .flatten()
    .map(|entry| entry.file_name().to_string_lossy().into_owned())
    .collect();

  let mut removed = Vec::new();
  for name in wipe_targets(&names) {
    let path = avd_dir.join(&name);
    let result = if path.is_dir() {
      std::fs::remove_dir_all(&path)
    } else {
      std::fs::remove_file(&path)
    };
    match result {
      Ok(()) => removed.push(path),
      // Gone between the listing and the unlink. Nothing to do and nothing
      // wrong: the wipe wanted it gone.
      Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
      Err(error) => {
        return Err(FleetError::io(format!(
          "could not remove {}: {error}. The emulator may still have it open, and without this \
           the next boot restores the state the wipe was meant to clear.",
          path.display()
        )));
      }
    }
  }
  Ok(removed)
}

// ---------------------------------------------------------------------------
// Cancellation registry
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Registry {
  tokens: Mutex<HashMap<String, CancellationToken>>,
}

fn registry() -> &'static Registry {
  static REGISTRY: OnceLock<Registry> = OnceLock::new();
  REGISTRY.get_or_init(Registry::default)
}

fn with_tokens<T>(action: impl FnOnce(&mut HashMap<String, CancellationToken>) -> T) -> T {
  let mut guard = match registry().tokens.lock() {
    Ok(guard) => guard,
    Err(poisoned) => poisoned.into_inner(),
  };
  action(&mut guard)
}

/// Register a batch and hand back its cancel token.
///
/// `Err` when a batch with the same id is already running: two batches sharing
/// an id means one cancel would stop both and the second report would overwrite
/// the first.
pub fn begin(batch_id: &str) -> Result<CancellationToken, FleetError> {
  if batch_id.trim().is_empty() {
    return Err(FleetError::rejected(
      "A batch needs an id so it can be cancelled and reported on.",
    ));
  }
  with_tokens(|tokens| {
    if tokens.contains_key(batch_id) {
      return Err(FleetError::rejected(format!(
        "A batch with the id {batch_id} is already running. Wait for it or cancel it first."
      )));
    }
    let token = CancellationToken::new();
    tokens.insert(batch_id.to_string(), token.clone());
    Ok(token)
  })
}

/// Drop a batch's token. Always call this when a batch finishes, however it
/// finished, or a later cancel reports success against nothing.
pub fn end(batch_id: &str) {
  with_tokens(|tokens| tokens.remove(batch_id));
}

/// Cancel a running batch. `false` when nothing is running under that id.
pub fn cancel(batch_id: &str) -> bool {
  with_tokens(|tokens| match tokens.get(batch_id) {
    Some(token) => {
      token.cancel();
      true
    }
    None => false,
  })
}

/// Cancel every running batch. Returns how many were running.
///
/// For the app's exit path. A batch is not a host process, so nothing here
/// leaks a child — but a "start all" loop that is still going would keep
/// launching emulators while the window is closing, and every one of those
/// would be a QEMU nothing is left to stop.
///
/// The tokens are left in the map: a batch removes its own id when its run
/// finishes, and a cancelled run still reaches that point.
pub fn cancel_all() -> usize {
  with_tokens(|tokens| {
    for token in tokens.values() {
      token.cancel();
    }
    tokens.len()
  })
}

/// The ids of every batch currently running.
pub fn in_flight() -> Vec<String> {
  let mut ids: Vec<String> = with_tokens(|tokens| tokens.keys().cloned().collect());
  ids.sort();
  ids
}

// ---------------------------------------------------------------------------
// Execution
// ---------------------------------------------------------------------------

impl BatchContext<'_> {
  /// The stores, for a start or a stop through [`crate::lifecycle`].
  fn fleet(&self) -> crate::lifecycle::Fleet<'_> {
    crate::lifecycle::Fleet {
      app: self.app,
      devices: self.devices,
      emulator: self.emulator,
      settings: self.settings,
    }
  }
}

/// Everything the executor needs that is not the request.
pub struct BatchContext<'a> {
  /// `None` in tests, where there is no window to push progress at.
  pub app: Option<&'a AppHandle>,
  pub devices: &'a DeviceStore,
  pub emulator: &'a EmulatorStore,
  /// Per-device locale, timezone and writable-system. A batch start builds the
  /// same launch flags an ordinary `start_device` would, so the two cannot
  /// drift into launching one device two different ways.
  pub settings: &'a crate::devsettings::SettingsStore,
  /// The devices directory, for the operations that touch AVD files.
  pub devices_dir: PathBuf,
}

/// What a batch was asked to do.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchRequest {
  /// Supplied by the caller so it can cancel before the command returns.
  pub batch_id: String,
  pub device_ids: Vec<String>,
  pub operation: BatchOperation,
  /// `None` uses [`DEFAULT_CONCURRENCY`].
  #[serde(default)]
  pub concurrency: Option<usize>,
}

/// Run one operation across a set of devices.
///
/// Never returns `Err` for a device-level failure: the whole point is that a
/// device that fails is a row in the report, not the end of the batch. The only
/// `Err` is a request that was wrong before anything ran.
pub async fn run(
  ctx: &BatchContext<'_>,
  request: &BatchRequest,
) -> Result<BatchReport, FleetError> {
  request.operation.validate()?;
  let token = begin(&request.batch_id)?;
  let report = execute(ctx, request, &token).await;
  end(&request.batch_id);
  Ok(report)
}

async fn execute(
  ctx: &BatchContext<'_>,
  request: &BatchRequest,
  token: &CancellationToken,
) -> BatchReport {
  let catalog = ctx.devices.list();
  let mut items = plan(&catalog, &request.device_ids, &request.operation);
  let total = items.len();

  // Every skip is already known, so tell the UI now rather than after the work.
  let mut finished = items.iter().filter(|item| item.state.is_final()).count();
  for item in &items {
    if item.state.is_final() {
      emit_item(ctx, &request.batch_id, item, finished, total);
    }
  }

  let pending: Vec<usize> = items
    .iter()
    .enumerate()
    .filter(|(_, item)| item.state == ItemState::Pending)
    .map(|(index, _)| index)
    .collect();

  let permits = Semaphore::new(clamp_concurrency(request.concurrency));
  let by_id: HashMap<&str, &Device> = catalog
    .iter()
    .map(|device| (device.id.as_str(), device))
    .collect();

  let outcomes = futures_util::future::join_all(pending.iter().map(|index| {
    let item = &items[*index];
    let device = by_id.get(item.device_id.as_str()).copied();
    let permits = &permits;
    async move {
      // A device that has not started yet when the cancel lands is cancelled
      // rather than abandoned mid-operation. One already inside an install
      // finishes: a half-written APK is worse than a slightly late stop.
      if token.is_cancelled() {
        return (
          *index,
          ItemState::Cancelled,
          Some("The batch was cancelled before this device's turn.".to_string()),
        );
      }
      let _permit = permits.acquire().await;
      if token.is_cancelled() {
        return (
          *index,
          ItemState::Cancelled,
          Some("The batch was cancelled before this device's turn.".to_string()),
        );
      }
      let Some(device) = device else {
        return (
          *index,
          ItemState::Skipped,
          Some("The device was deleted while the batch was running.".to_string()),
        );
      };
      match run_one(ctx, &request.operation, device).await {
        Ok(message) => (*index, ItemState::Succeeded, Some(message)),
        Err(error) if error.is_cancelled() => (*index, ItemState::Cancelled, Some(error.message)),
        Err(error) => (*index, ItemState::Failed, Some(error.message)),
      }
    }
  }))
  .await;

  for (index, state, message) in outcomes {
    items[index].state = state;
    items[index].message = message;
    finished += 1;
    emit_item(ctx, &request.batch_id, &items[index], finished, total);
  }

  summarise(&request.batch_id, &request.operation, items)
}

fn emit_item(
  ctx: &BatchContext<'_>,
  batch_id: &str,
  item: &BatchItem,
  finished: usize,
  total: usize,
) {
  emit(
    ctx.app,
    EVENT_BATCH_PROGRESS,
    &BatchProgress {
      batch_id: batch_id.to_string(),
      device_id: item.device_id.clone(),
      display_name: item.display_name.clone(),
      state: item.state,
      message: item.message.clone(),
      finished,
      total,
    },
  );
}

/// Do the operation to one device. Returns the sentence shown on success.
async fn run_one(
  ctx: &BatchContext<'_>,
  operation: &BatchOperation,
  device: &Device,
) -> Result<String, FleetError> {
  let sdk_path = match (operation.needs_sdk(), sdk::detect_sdk()) {
    (true, None) => return Err(FleetError::no_sdk()),
    (_, found) => found,
  };
  match operation {
    BatchOperation::Start { headless } => {
      sdk_path.ok_or_else(FleetError::no_sdk)?;
      start_one(ctx, device, *headless).await
    }
    BatchOperation::Stop => {
      sdk_path.ok_or_else(FleetError::no_sdk)?;
      stop_one(ctx, device).await
    }
    BatchOperation::SnapshotSave { name } => {
      snapshot(device, Verb::SnapshotSave { name: name.clone() }, name).await
    }
    BatchOperation::SnapshotLoad { name } => {
      snapshot(device, Verb::SnapshotLoad { name: name.clone() }, name).await
    }
    BatchOperation::SnapshotDelete { name } => {
      snapshot(device, Verb::SnapshotDelete { name: name.clone() }, name).await
    }
    BatchOperation::InstallApk { apk_path, options } => {
      install_one(device, Path::new(apk_path), options).await
    }
    BatchOperation::Wipe => {
      let dir = ctx.devices_dir.join(format!("{}.avd", device.avd_name));
      wipe_one(ctx, device, &dir).await
    }
    BatchOperation::SetProperty { key, value } => set_property(device, key, value).await,
    BatchOperation::Pause | BatchOperation::Resume => pause_one(ctx, operation, device).await,
  }
}

async fn pause_one(
  ctx: &BatchContext<'_>,
  operation: &BatchOperation,
  device: &Device,
) -> Result<String, FleetError> {
  let app = ctx
    .app
    .ok_or_else(|| FleetError::tool("pause needs the app"))?;
  if matches!(operation, BatchOperation::Pause) {
    crate::vmstate::pause(app, &device.id)
      .await
      .map_err(FleetError::tool)?;
    Ok(format!("{} is paused.", device.display_name))
  } else {
    crate::vmstate::resume(app, &device.id)
      .await
      .map_err(FleetError::tool)?;
    Ok(format!("{} runs again.", device.display_name))
  }
}

async fn start_one(
  ctx: &BatchContext<'_>,
  device: &Device,
  headless: bool,
) -> Result<String, FleetError> {
  // A batch start is an ordinary start: the same function, so "Start" and
  // "Start all" cannot launch one device two different ways.
  let fleet = ctx.fleet();
  let started = launch::launch(
    &fleet,
    launch::Launch {
      device,
      role: launch::Role::Primary,
      headless,
    },
  )
  .await
  .map_err(|e| FleetError::tool(format!("could not start {}: {e}", device.display_name)))?;

  // The concurrency permit is held until the boot ends. Released at the
  // spawn, every device of the batch booted at the same time.
  match wait_for_boot(ctx, &device.id).await {
    DeviceStatus::Running => Ok(format!(
      "{} is running on port {}.",
      device.display_name, started.launched.console_port
    )),
    DeviceStatus::NotResponding => Ok(format!(
      "{} started on port {} but does not respond yet.",
      device.display_name, started.launched.console_port
    )),
    _ => {
      let reason = ctx
        .devices
        .get(&device.id)
        .and_then(|record| record.error_message)
        .unwrap_or_else(|| "The emulator stopped during its boot.".to_string());
      Err(FleetError::tool(format!(
        "{} did not boot: {reason}",
        device.display_name
      )))
    }
  }
}

/// How often a batch start reads the record while it waits for a boot.
const BOOT_WAIT_POLL: Duration = Duration::from_secs(1);

/// Wait until the watcher has settled a boot: `Running`, `NotResponding`, or
/// an inactive state. The watcher's boot deadline bounds the wait; this one
/// only stops a record that never moves from holding the batch for ever.
async fn wait_for_boot(ctx: &BatchContext<'_>, device_id: &str) -> DeviceStatus {
  let deadline =
    tokio::time::Instant::now() + crate::runtime::supervisor::BOOT_DEADLINE + BOOT_WAIT_POLL * 30;
  loop {
    let status = ctx
      .devices
      .get(device_id)
      .map_or(DeviceStatus::Stopped, |record| record.status);
    if status != DeviceStatus::Booting || tokio::time::Instant::now() >= deadline {
      return status;
    }
    tokio::time::sleep(BOOT_WAIT_POLL).await;
  }
}

async fn stop_one(ctx: &BatchContext<'_>, device: &Device) -> Result<String, FleetError> {
  // The same stop as the Stop button: recordings finish, the device's
  // routes, streams and logcat stop, fan-out siblings go first, and the
  // emulator gets the time to save.
  let siblings = instances::list_for_device(&device.id)
    .into_iter()
    .filter(|record| record.role.is_read_only())
    .count();
  let outcome = crate::lifecycle::stop::stop(&ctx.fleet(), device)
    .await
    .map_err(FleetError::io)?;
  let tail = match siblings {
    0 => String::new(),
    1 => " Its 1 extra instance was stopped too.".to_string(),
    n => format!(" Its {n} extra instances were stopped too."),
  };
  crate::lifecycle::stop::describe(device, &outcome)
    .map(|message| format!("{message}{tail}"))
    .map_err(FleetError::tool)
}

/// Send a snapshot verb, but only to an instance that is allowed one.
///
/// The [`SnapshotTarget`] is the gate: it cannot be built for a read-only
/// fan-out instance, so this function cannot be reached for one. A device's own
/// record is always the writable primary, which is why the role here is
/// [`InstanceRole::Primary`].
async fn snapshot(device: &Device, verb: Verb, name: &str) -> Result<String, FleetError> {
  let target = SnapshotTarget::of(InstanceRole::Primary, &device.instance_id, device.port)?;
  let console_target = console::ConsoleTarget {
    instance_id: target.instance_id().to_string(),
    port: target.console_port(),
    adb_path: sdk::detect_sdk().map(|sdk| sdk::get_adb_path(&sdk)),
  };
  let action = verb_action(&verb);
  match console::pool()
    .execute_with(&console_target, &verb, crate::snapshot::VERB_TIMEOUT)
    .await
  {
    Ok(reply) => Ok(format!(
      "{action} \"{name}\" on {}: {}",
      device.display_name,
      first_line(&reply.text())
    )),
    Err(error) => Err(FleetError::tool(format!(
      "could not {} snapshot \"{name}\" on {}: {}",
      action.to_ascii_lowercase(),
      device.display_name,
      error.message
    ))),
  }
}

fn verb_action(verb: &Verb) -> &'static str {
  match verb {
    Verb::SnapshotSave { .. } => "Saved",
    Verb::SnapshotLoad { .. } => "Loaded",
    Verb::SnapshotDelete { .. } => "Deleted",
    _ => "Ran",
  }
}

fn first_line(text: &str) -> String {
  text
    .lines()
    .map(str::trim)
    .find(|line| !line.is_empty())
    .unwrap_or("OK")
    .to_string()
}

/// The device's ABI list, for split selection.
///
/// An empty answer is safe rather than a failure: `choose_for_device` treats it
/// as "do not guess" and sends every APK, which is what would have happened
/// without the check at all. So a `getprop` that fails costs a slightly larger
/// install, never a wrong one.
async fn device_abis(adb: &Adb, serial: &adb::serial::Serial) -> Vec<String> {
  match adb::shell::getprop(adb, serial, "ro.product.cpu.abilist").await {
    Ok(Some(value)) => crate::apps::apk::parse_abilist(&value),
    _ => Vec::new(),
  }
}

async fn install_one(
  device: &Device,
  apk: &Path,
  options: &adb::install::InstallOptions,
) -> Result<String, FleetError> {
  let adb = Adb::detect().map_err(|_| FleetError::no_sdk())?;
  // The serial is proved to still belong to this AVD before an install lands.
  // A console port is a lease the pool re-issues the moment a device stops, so
  // a record read a second ago can already name a different emulator, and an
  // APK installed onto the wrong device is invisible to the user.
  let serial = adb::serial::resolve_device(&adb, device)
    .await
    .map_err(|e| FleetError::tool(format!("{}: {e}", device.display_name)))?;
  // The same pipeline `install_apk` uses, so a batch install understands the
  // same file formats a single install does. It used to call
  // `adb::install::install` on a bare path, which meant a `.apks` bundle
  // installed from the device screen and failed from a batch — and the split
  // selection that makes a bundle installable at all lived in only one of them.
  let abis = device_abis(&adb, &serial).await;
  let result = crate::apps::install::install_source(&adb, &serial, apk, options, &abis)
    .await
    .map_err(|e| {
      FleetError::tool(format!(
        "could not install {} on {}: {e}",
        apk.display(),
        device.display_name
      ))
    })?;
  if result.success {
    Ok(format!(
      "{} installed on {}.",
      apk
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| apk.display().to_string()),
      device.display_name
    ))
  } else {
    Err(FleetError::tool(format!(
      "{} refused {}: {}",
      device.display_name,
      apk.display(),
      result.message
    )))
  }
}

async fn wipe_one(
  ctx: &BatchContext<'_>,
  device: &Device,
  avd_dir: &Path,
) -> Result<String, FleetError> {
  // Two independent proofs the AVD is closed, exactly as `delete_device` does:
  // the record's status was checked by `plan`, and this is the process handle.
  if ctx.emulator.is_running_instance(&device.instance_id) {
    return Err(FleetError::busy(&device.display_name, "wiped"));
  }
  if let instances::LockVerdict::Held { detail, .. } =
    instances::inspect_locks(avd_dir, &device.avd_name).await
  {
    return Err(FleetError::new(super::FleetErrorKind::LockHeld, detail));
  }
  let removed = wipe(avd_dir)?;
  // The snapshots went with the data, so a policy that names one would fail
  // the next start; and the guest forgot its locale.
  let reset = ctx.devices.mutate(&device.id, |record| {
    record.boot_policy = crate::snapshot::policy::policy_after_wipe(&record.boot_policy);
    record.applied_locale = None;
  });
  if let Err(e) = reset {
    log::warn!(
      "could not reset the boot policy of {} after a wipe: {e}",
      device.id
    );
  }
  Ok(format!(
    "{} was reset to its factory data ({} file(s) removed). Its next start is a full first boot.",
    device.display_name,
    removed.len()
  ))
}

async fn set_property(device: &Device, key: &str, value: &str) -> Result<String, FleetError> {
  validate_property(key, value)?;
  let adb = Adb::detect().map_err(|_| FleetError::no_sdk())?;
  let serial = adb::serial::resolve_device(&adb, device)
    .await
    .map_err(|e| FleetError::tool(format!("{}: {e}", device.display_name)))?;
  let args = vec![
    "setprop".to_string(),
    key.trim().to_string(),
    value.to_string(),
  ];
  let captured = adb::shell::run(
    &adb,
    &serial,
    &args,
    adb::shell::Quoting::Quoted,
    adb::SHELL_TIMEOUT,
  )
  .await
  .map_err(|e| {
    FleetError::tool(format!(
      "could not set {key} on {}: {e}",
      device.display_name
    ))
  })?;
  if captured.success() {
    return Ok(format!(
      "{key} was set to \"{value}\" on {}.",
      device.display_name
    ));
  }
  // Verified on a live emulator: a refused setprop exits 1 and prints
  // `Failed to set property 'ro.product.model' to 'Nope'.` The device's own
  // words are the most useful thing we can show.
  Err(FleetError::tool(format!(
    "{} refused to set {key}: {}",
    device.display_name,
    first_line(&captured.combined_text())
  )))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::device::DeviceStatus;

  fn device(id: &str, status: DeviceStatus, port: u16) -> Device {
    Device {
      id: id.to_string(),
      display_name: format!("Device {id}"),
      avd_name: format!("emufleet_{id}"),
      status,
      port,
      instance_id: format!("instance-{id}"),
      ..Device::default()
    }
  }

  fn ids(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| (*v).to_string()).collect()
  }

  // -- operations ------------------------------------------------------------

  #[test]
  fn each_operation_knows_which_state_it_needs() {
    assert!(BatchOperation::Stop.requires_running());
    assert!(
      BatchOperation::SetProperty {
        key: "a".to_string(),
        value: "b".to_string()
      }
      .requires_running()
    );
    assert!(BatchOperation::Start { headless: true }.requires_stopped());
    assert!(BatchOperation::Wipe.requires_stopped());
    assert!(!BatchOperation::Wipe.requires_running());
    assert!(
      !BatchOperation::Wipe.needs_sdk(),
      "a wipe is a filesystem operation and works without an SDK"
    );
    assert!(BatchOperation::Stop.needs_sdk());
  }

  #[test]
  fn an_empty_snapshot_name_is_refused_once_rather_than_per_device() {
    let error = BatchOperation::SnapshotSave {
      name: "  ".to_string(),
    }
    .validate()
    .expect_err("blank");
    assert!(error.message.contains("needs a name"), "{error}");
    assert!(
      BatchOperation::SnapshotSave {
        name: "clean".to_string()
      }
      .validate()
      .is_ok()
    );
  }

  #[test]
  fn an_apk_that_is_not_a_file_is_refused_before_the_batch_starts() {
    let error = BatchOperation::InstallApk {
      apk_path: "/definitely/not/here.apk".to_string(),
      options: adb::install::InstallOptions::default(),
    }
    .validate()
    .expect_err("missing");
    assert!(
      error.message.contains("/definitely/not/here.apk"),
      "{error}"
    );

    let file = tempfile::NamedTempFile::new().expect("tempfile");
    assert!(
      BatchOperation::InstallApk {
        apk_path: file.path().to_string_lossy().into_owned(),
        options: adb::install::InstallOptions::default(),
      }
      .validate()
      .is_ok()
    );
  }

  #[test]
  fn a_property_that_would_change_the_command_shape_is_refused() {
    assert!(validate_property("debug.hwui.renderer", "skiagl").is_ok());
    assert!(validate_property("persist.sys.timezone", "Europe/London").is_ok());
    assert!(validate_property("", "x").is_err());
    let dashed = validate_property("-rf", "x").expect_err("option-like");
    assert!(dashed.message.contains("option"), "{dashed}");
    let spaced = validate_property("a b", "x").expect_err("space");
    assert!(spaced.message.contains("property name"), "{spaced}");
    let injected = validate_property("a", "x\nsetprop b c").expect_err("newline");
    assert!(injected.message.contains("control character"), "{injected}");
  }

  // -- planning --------------------------------------------------------------

  #[test]
  fn a_stopped_device_is_skipped_for_an_operation_that_needs_it_running() {
    let catalog = vec![device("a", DeviceStatus::Stopped, 0)];
    let items = plan(&catalog, &ids(&["a"]), &BatchOperation::Stop);
    assert_eq!(items[0].state, ItemState::Skipped);
    let message = items[0].message.as_deref().expect("a reason");
    assert!(message.contains("Device a"), "{message}");
    assert!(message.contains("not running"), "{message}");
    assert!(message.contains("Start it first"), "{message}");
  }

  #[test]
  fn a_running_device_is_skipped_for_an_operation_that_needs_it_stopped() {
    let catalog = vec![device("a", DeviceStatus::Running, 5554)];
    for operation in [
      BatchOperation::Wipe,
      BatchOperation::Start { headless: true },
    ] {
      let items = plan(&catalog, &ids(&["a"]), &operation);
      assert_eq!(items[0].state, ItemState::Skipped, "{operation:?}");
      let message = items[0].message.as_deref().expect("a reason");
      assert!(message.contains("Stop it first"), "{message}");
      assert!(!message.contains("wipeed"), "{message}");
      // The naive `format!("{}ed", ...)` also mangles "stop"; both are caught
      // by requiring the passive label, which is a hand-written table.
      assert!(message.contains(operation.passive_label()), "{message}");
    }
    let wiped = plan(&catalog, &ids(&["a"]), &BatchOperation::Wipe);
    assert!(
      wiped[0]
        .message
        .as_deref()
        .expect("a reason")
        .contains("reset to factory data"),
      "{:?}",
      wiped[0].message
    );
  }

  /// Every message a user reads is assembled from these two, so neither may be
  /// a mangled verb.
  #[test]
  fn every_operation_has_a_readable_active_and_passive_label() {
    for operation in [
      BatchOperation::Start { headless: true },
      BatchOperation::Stop,
      BatchOperation::SnapshotSave {
        name: "x".to_string(),
      },
      BatchOperation::SnapshotLoad {
        name: "x".to_string(),
      },
      BatchOperation::SnapshotDelete {
        name: "x".to_string(),
      },
      BatchOperation::InstallApk {
        apk_path: "/tmp/a.apk".to_string(),
        options: adb::install::InstallOptions::default(),
      },
      BatchOperation::Wipe,
      BatchOperation::SetProperty {
        key: "k".to_string(),
        value: "v".to_string(),
      },
      BatchOperation::Pause,
      BatchOperation::Resume,
    ] {
      let active = operation.label();
      let passive = operation.passive_label();
      assert!(!active.is_empty() && !passive.is_empty(), "{operation:?}");
      assert_ne!(active, passive, "{operation:?}");
      // Both read inside a sentence, so neither starts with a capital.
      assert!(
        active.starts_with(|c: char| c.is_ascii_lowercase()),
        "{active}"
      );
      assert!(
        passive.starts_with(|c: char| c.is_ascii_lowercase()),
        "{passive}"
      );
    }
  }

  /// A record left `Running` by a crashed session can carry a zero port.
  /// Nothing can reach it, so it must be a skip with a reason rather than a
  /// console call to port 0.
  #[test]
  fn a_running_record_with_no_port_is_skipped_with_a_reason() {
    let catalog = vec![device("a", DeviceStatus::Running, 0)];
    let items = plan(&catalog, &ids(&["a"]), &BatchOperation::Stop);
    assert_eq!(items[0].state, ItemState::Skipped);
    let message = items[0].message.as_deref().expect("a reason");
    assert!(message.contains("no console port"), "{message}");
  }

  #[test]
  fn a_device_that_is_gone_is_a_row_rather_than_a_failed_batch() {
    let items = plan(&[], &ids(&["ghost"]), &BatchOperation::Stop);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].state, ItemState::Skipped);
    assert_eq!(items[0].display_name, "ghost");
    assert!(
      items[0]
        .message
        .as_deref()
        .expect("reason")
        .contains("ghost"),
      "the id has to be in the message when there is no name to show"
    );
  }

  #[test]
  fn a_device_selected_twice_is_only_acted_on_once() {
    let catalog = vec![device("a", DeviceStatus::Running, 5554)];
    let items = plan(&catalog, &ids(&["a", "a"]), &BatchOperation::Stop);
    assert_eq!(items[0].state, ItemState::Pending);
    assert_eq!(items[1].state, ItemState::Skipped);
    assert!(
      items[1]
        .message
        .as_deref()
        .expect("reason")
        .contains("twice")
    );
  }

  #[test]
  fn the_order_the_user_selected_is_the_order_of_the_report() {
    let catalog = vec![
      device("a", DeviceStatus::Running, 5554),
      device("b", DeviceStatus::Running, 5556),
      device("c", DeviceStatus::Running, 5558),
    ];
    let items = plan(&catalog, &ids(&["c", "a", "b"]), &BatchOperation::Stop);
    let order: Vec<&str> = items.iter().map(|item| item.device_id.as_str()).collect();
    assert_eq!(order, vec!["c", "a", "b"]);
  }

  // -- concurrency -----------------------------------------------------------

  #[test]
  fn concurrency_is_clamped_to_something_the_machine_survives() {
    assert_eq!(clamp_concurrency(None), DEFAULT_CONCURRENCY);
    assert_eq!(clamp_concurrency(Some(0)), DEFAULT_CONCURRENCY);
    assert_eq!(clamp_concurrency(Some(1)), 1);
    assert_eq!(clamp_concurrency(Some(4)), 4);
    assert_eq!(clamp_concurrency(Some(1000)), MAX_CONCURRENCY);
  }

  // -- summarising -----------------------------------------------------------

  #[test]
  fn a_partial_failure_is_reported_as_one() {
    let items = vec![
      BatchItem {
        device_id: "a".to_string(),
        display_name: "A".to_string(),
        state: ItemState::Succeeded,
        message: None,
      },
      BatchItem {
        device_id: "b".to_string(),
        display_name: "B".to_string(),
        state: ItemState::Failed,
        message: Some("adb install failed (1): INSTALL_FAILED_TEST_ONLY".to_string()),
      },
      BatchItem {
        device_id: "c".to_string(),
        display_name: "C".to_string(),
        state: ItemState::Skipped,
        message: Some("not running".to_string()),
      },
      BatchItem {
        device_id: "d".to_string(),
        display_name: "D".to_string(),
        state: ItemState::Cancelled,
        message: Some("cancelled".to_string()),
      },
    ];
    let report = summarise("batch-1", &BatchOperation::Stop, items);
    assert_eq!(report.total, 4);
    assert_eq!(report.succeeded, 1);
    assert_eq!(report.failed, 1);
    assert_eq!(report.skipped, 1);
    assert_eq!(report.cancelled, 1);
    assert!(report.has_problems());
    assert_eq!(report.operation, "stop");
    assert_eq!(report.batch_id, "batch-1");
  }

  /// A row that never reached a final state is a failure, not a silent
  /// success. Counting only `Failed` would let a bug in the executor report a
  /// clean batch that did nothing.
  #[test]
  fn a_row_left_unfinished_counts_as_failed() {
    let items = vec![BatchItem {
      device_id: "a".to_string(),
      display_name: "A".to_string(),
      state: ItemState::Pending,
      message: None,
    }];
    let report = summarise("b", &BatchOperation::Stop, items);
    assert_eq!(report.failed, 1);
    assert_eq!(report.succeeded, 0);
  }

  #[test]
  fn an_all_clear_batch_reports_no_problems() {
    let items = vec![BatchItem {
      device_id: "a".to_string(),
      display_name: "A".to_string(),
      state: ItemState::Succeeded,
      message: Some("stopped".to_string()),
    }];
    let report = summarise("b", &BatchOperation::Stop, items);
    assert!(!report.has_problems());
  }

  #[test]
  fn a_state_is_final_only_once_nothing_more_will_happen_to_it() {
    assert!(!ItemState::Pending.is_final());
    assert!(!ItemState::Running.is_final());
    for state in [
      ItemState::Succeeded,
      ItemState::Failed,
      ItemState::Skipped,
      ItemState::Cancelled,
    ] {
      assert!(state.is_final(), "{state:?}");
    }
  }

  // -- wipe ------------------------------------------------------------------

  #[test]
  fn a_wipe_removes_the_generated_data_and_keeps_the_pristine_images() {
    let listing: Vec<String> = [
      "config.ini",
      "userdata.img",
      "userdata-qemu.img",
      "userdata-qemu.img.qcow2",
      "cache.img",
      "cache.img.qcow2",
      "encryptionkey.img",
      "encryptionkey.img.qcow2",
      "sdcard.img",
      "snapshots",
      "hardware-qemu.ini",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();

    let targets = wipe_targets(&listing);
    assert!(targets.contains(&"userdata-qemu.img".to_string()));
    assert!(targets.contains(&"userdata-qemu.img.qcow2".to_string()));
    assert!(targets.contains(&"cache.img.qcow2".to_string()));
    assert!(
      targets.contains(&"snapshots".to_string()),
      "a surviving Quickboot snapshot restores the state the wipe was meant to clear"
    );
    for kept in WIPE_KEEPS {
      assert!(
        !targets.contains(&(*kept).to_string()),
        "{kept} is what the emulator copies from; removing it breaks the AVD"
      );
    }
  }

  #[test]
  fn wiping_on_disk_removes_exactly_those_entries() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let avd = dir.path().join("emufleet_a.avd");
    std::fs::create_dir_all(avd.join("snapshots/default_boot")).expect("mkdir");
    for name in [
      "config.ini",
      "userdata.img",
      "userdata-qemu.img",
      "userdata-qemu.img.qcow2",
      "cache.img",
      "cache.img.qcow2",
    ] {
      std::fs::write(avd.join(name), b"x").expect("write");
    }
    std::fs::write(avd.join("snapshots/default_boot/ram.bin"), b"x").expect("write");

    let removed = wipe(&avd).expect("wipe");
    assert_eq!(removed.len(), 4, "{removed:?}");
    assert!(!avd.join("userdata-qemu.img").exists());
    assert!(!avd.join("userdata-qemu.img.qcow2").exists());
    assert!(!avd.join("cache.img.qcow2").exists());
    assert!(!avd.join("snapshots").exists());
    assert!(avd.join("userdata.img").exists(), "the initdata survives");
    assert!(avd.join("config.ini").exists());
    assert!(avd.join("cache.img").exists());

    // Idempotent: a second wipe finds nothing and is not an error.
    assert!(wipe(&avd).expect("second wipe").is_empty());
  }

  #[test]
  fn wiping_a_directory_that_is_not_there_says_so() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let error = wipe(&dir.path().join("nope.avd")).expect_err("missing");
    assert!(error.message.contains("nope.avd"), "{error}");
  }

  // -- the cancel registry ---------------------------------------------------

  #[test]
  fn a_batch_registers_cancels_and_ends() {
    let id = "fleet-batch-test-1";
    let token = begin(id).expect("begin");
    assert!(!token.is_cancelled());
    assert!(in_flight().contains(&id.to_string()));

    assert!(
      begin(id).is_err(),
      "two batches under one id would share a cancel"
    );

    assert!(cancel(id), "a registered batch is cancellable");
    assert!(token.is_cancelled());

    end(id);
    assert!(!in_flight().contains(&id.to_string()));
    assert!(!cancel(id), "cancelling a finished batch reports honestly");
  }

  #[test]
  fn a_batch_needs_an_id_to_be_cancellable() {
    let error = begin("   ").expect_err("blank id");
    assert!(error.message.contains("id"), "{error}");
  }

  // -- the snapshot constraint, at the batch level ---------------------------

  /// The type gate proved from this side: a read-only instance cannot be turned
  /// into the target a snapshot verb needs, so `snapshot` is unreachable for
  /// one.
  #[test]
  fn a_read_only_instance_cannot_be_given_a_batch_snapshot_operation() {
    assert!(SnapshotTarget::of(InstanceRole::Primary, "i", 5554).is_ok());
    let error = SnapshotTarget::of(InstanceRole::ReadOnly, "i", 5556).expect_err("refused");
    assert!(error.message.contains("read-only"), "{error}");
  }

  // -- messages --------------------------------------------------------------

  #[test]
  fn a_console_reply_is_reduced_to_its_first_useful_line() {
    assert_eq!(first_line("\n\nOK: saved\nmore\n"), "OK: saved");
    assert_eq!(first_line(""), "OK");
  }

  #[test]
  fn every_snapshot_verb_has_a_word_for_what_it_did() {
    assert_eq!(
      verb_action(&Verb::SnapshotSave {
        name: "x".to_string()
      }),
      "Saved"
    );
    assert_eq!(
      verb_action(&Verb::SnapshotLoad {
        name: "x".to_string()
      }),
      "Loaded"
    );
    assert_eq!(
      verb_action(&Verb::SnapshotDelete {
        name: "x".to_string()
      }),
      "Deleted"
    );
    assert_eq!(verb_action(&Verb::Ping), "Ran");
  }

  // -- the executor ----------------------------------------------------------

  /// The executor with nothing to do still produces a complete report, and the
  /// cancel registry is left clean afterwards.
  #[tokio::test]
  async fn a_batch_of_skips_reports_them_all_and_releases_its_id() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let devices = DeviceStore::new(dir.path().to_path_buf());
    devices
      .insert(device("a", DeviceStatus::Stopped, 0))
      .expect("insert");
    let emulator = EmulatorStore::new();
    let settings = crate::devsettings::SettingsStore::new(dir.path().to_path_buf());
    let ctx = BatchContext {
      app: None,
      devices: &devices,
      emulator: &emulator,
      settings: &settings,
      devices_dir: dir.path().to_path_buf(),
    };
    let request = BatchRequest {
      batch_id: "fleet-batch-test-2".to_string(),
      device_ids: ids(&["a", "ghost"]),
      operation: BatchOperation::Stop,
      concurrency: Some(4),
    };

    let report = run(&ctx, &request).await.expect("report");
    assert_eq!(report.total, 2);
    assert_eq!(report.skipped, 2);
    assert_eq!(report.succeeded, 0);
    assert_eq!(report.failed, 0);
    assert!(
      !in_flight().contains(&"fleet-batch-test-2".to_string()),
      "the id must be released however the batch ended"
    );
  }

  /// A cancel taken before any device's turn leaves every pending row
  /// `Cancelled` — not `Failed`, and not silently succeeded.
  #[tokio::test]
  async fn a_batch_cancelled_up_front_cancels_its_rows_rather_than_failing_them() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let devices = DeviceStore::new(dir.path().to_path_buf());
    devices
      .insert(device("a", DeviceStatus::Stopped, 0))
      .expect("insert");
    devices
      .insert(device("b", DeviceStatus::Stopped, 0))
      .expect("insert");
    let emulator = EmulatorStore::new();
    let settings = crate::devsettings::SettingsStore::new(dir.path().to_path_buf());
    let ctx = BatchContext {
      app: None,
      devices: &devices,
      emulator: &emulator,
      settings: &settings,
      devices_dir: dir.path().to_path_buf(),
    };
    let request = BatchRequest {
      batch_id: "fleet-batch-test-3".to_string(),
      device_ids: ids(&["a", "b"]),
      // A wipe needs no SDK and no emulator, so this exercises the executor
      // rather than the environment.
      operation: BatchOperation::Wipe,
      concurrency: Some(1),
    };

    let token = begin(&request.batch_id).expect("begin");
    token.cancel();
    let report = execute(&ctx, &request, &token).await;
    end(&request.batch_id);

    assert_eq!(report.cancelled, 2, "{report:?}");
    assert_eq!(report.failed, 0);
    assert!(
      report.items.iter().all(|item| item
        .message
        .as_deref()
        .is_some_and(|m| m.contains("cancelled"))),
      "{:?}",
      report.items
    );
  }

  /// The core promise: one device failing must not stop the others. Both AVD
  /// directories are missing, so both wipes fail, and both are reported.
  #[tokio::test]
  async fn one_failure_does_not_abort_the_rest_of_the_batch() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let devices = DeviceStore::new(dir.path().to_path_buf());
    devices
      .insert(device("a", DeviceStatus::Stopped, 0))
      .expect("insert");
    devices
      .insert(device("b", DeviceStatus::Stopped, 0))
      .expect("insert");
    // Only b has an AVD on disk, so a fails and b succeeds.
    let avd_b = dir.path().join("emufleet_b.avd");
    std::fs::create_dir_all(&avd_b).expect("mkdir");
    std::fs::write(avd_b.join("userdata-qemu.img"), b"x").expect("write");

    let emulator = EmulatorStore::new();
    let settings = crate::devsettings::SettingsStore::new(dir.path().to_path_buf());
    let ctx = BatchContext {
      app: None,
      devices: &devices,
      emulator: &emulator,
      settings: &settings,
      devices_dir: dir.path().to_path_buf(),
    };
    let report = run(
      &ctx,
      &BatchRequest {
        batch_id: "fleet-batch-test-4".to_string(),
        device_ids: ids(&["a", "b"]),
        operation: BatchOperation::Wipe,
        concurrency: Some(2),
      },
    )
    .await
    .expect("report");

    assert_eq!(report.total, 2);
    assert_eq!(report.failed, 1, "{report:?}");
    assert_eq!(report.succeeded, 1, "{report:?}");
    let failed = report
      .items
      .iter()
      .find(|item| item.state == ItemState::Failed)
      .expect("a failed row");
    assert_eq!(failed.device_id, "a");
    assert!(
      failed
        .message
        .as_deref()
        .expect("a reason")
        .contains("emufleet_a.avd"),
      "the message must name what was attempted: {:?}",
      failed.message
    );
    assert!(!avd_b.join("userdata-qemu.img").exists(), "b really ran");
  }

  #[tokio::test]
  async fn a_request_that_is_wrong_up_front_never_starts_a_batch() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let devices = DeviceStore::new(dir.path().to_path_buf());
    let emulator = EmulatorStore::new();
    let settings = crate::devsettings::SettingsStore::new(dir.path().to_path_buf());
    let ctx = BatchContext {
      app: None,
      devices: &devices,
      emulator: &emulator,
      settings: &settings,
      devices_dir: dir.path().to_path_buf(),
    };
    let error = run(
      &ctx,
      &BatchRequest {
        batch_id: "fleet-batch-test-5".to_string(),
        device_ids: ids(&["a"]),
        operation: BatchOperation::SnapshotSave {
          name: String::new(),
        },
        concurrency: None,
      },
    )
    .await
    .expect_err("blank snapshot name");
    assert!(error.message.contains("needs a name"), "{error}");
    assert!(
      !in_flight().contains(&"fleet-batch-test-5".to_string()),
      "a rejected request must not leave a token behind"
    );
  }

  #[test]
  fn the_request_deserialises_from_the_shape_the_frontend_sends() {
    let request: BatchRequest = serde_json::from_str(
      r#"{"batchId":"b1","deviceIds":["a","b"],
          "operation":{"kind":"setProperty","key":"debug.x","value":"1"},
          "concurrency":3}"#,
    )
    .expect("deserialise");
    assert_eq!(request.batch_id, "b1");
    assert_eq!(request.device_ids, ids(&["a", "b"]));
    assert_eq!(request.concurrency, Some(3));
    assert_eq!(
      request.operation,
      BatchOperation::SetProperty {
        key: "debug.x".to_string(),
        value: "1".to_string()
      }
    );

    let without: BatchRequest =
      serde_json::from_str(r#"{"batchId":"b2","deviceIds":[],"operation":{"kind":"stop"}}"#)
        .expect("deserialise");
    assert_eq!(without.concurrency, None, "concurrency is optional");
  }

  /// `rename_all` on an enum renames variants, not the fields inside a struct
  /// variant. Without `rename_all_fields` this arrives as `apk_path` while
  /// everything else in the subsystem is camelCase, and the frontend's
  /// `apkPath` is rejected at the boundary.
  #[test]
  fn a_struct_variants_fields_are_camel_case_like_every_other_type_here() {
    let json = serde_json::to_value(&BatchOperation::InstallApk {
      apk_path: "/tmp/app.apk".to_string(),
      options: adb::install::InstallOptions {
        reinstall: true,
        ..adb::install::InstallOptions::default()
      },
    })
    .expect("serialise");
    assert_eq!(json["kind"], "installApk");
    assert_eq!(json["apkPath"], "/tmp/app.apk");
    assert!(json["apk_path"].is_null(), "{json}");
    // `InstallOptions` belongs to the adb layer and keeps its own snake_case
    // field names; `@/types/adb` already mirrors it that way.
    assert_eq!(json["options"]["reinstall"], true);
    assert_eq!(json["options"]["allow_test"], false);

    let parsed: BatchOperation = serde_json::from_str(
      r#"{"kind":"installApk","apkPath":"/tmp/app.apk","options":{"reinstall":true}}"#,
    )
    .expect("deserialise");
    assert_eq!(
      parsed,
      BatchOperation::InstallApk {
        apk_path: "/tmp/app.apk".to_string(),
        options: adb::install::InstallOptions {
          reinstall: true,
          ..adb::install::InstallOptions::default()
        },
      }
    );

    // The other variants, so a rename anywhere fails here rather than in the UI.
    let shapes = [
      (BatchOperation::Start { headless: true }, "start"),
      (BatchOperation::Stop, "stop"),
      (
        BatchOperation::SnapshotSave {
          name: "x".to_string(),
        },
        "snapshotSave",
      ),
      (
        BatchOperation::SnapshotLoad {
          name: "x".to_string(),
        },
        "snapshotLoad",
      ),
      (
        BatchOperation::SnapshotDelete {
          name: "x".to_string(),
        },
        "snapshotDelete",
      ),
      (BatchOperation::Wipe, "wipe"),
      (
        BatchOperation::SetProperty {
          key: "k".to_string(),
          value: "v".to_string(),
        },
        "setProperty",
      ),
    ];
    for (operation, kind) in shapes {
      let json = serde_json::to_value(&operation).expect("serialise");
      assert_eq!(json["kind"], kind, "{operation:?}");
    }
  }

  #[test]
  fn the_report_serialises_with_the_field_names_the_frontend_expects() {
    let report = summarise(
      "b1",
      &BatchOperation::Start { headless: true },
      vec![BatchItem {
        device_id: "a".to_string(),
        display_name: "My Pixel".to_string(),
        state: ItemState::Succeeded,
        message: Some("booting".to_string()),
      }],
    );
    let json = serde_json::to_value(&report).expect("serialise");
    assert_eq!(json["batchId"], "b1");
    assert_eq!(json["operation"], "start");
    assert_eq!(json["succeeded"], 1);
    assert_eq!(json["items"][0]["deviceId"], "a");
    assert_eq!(json["items"][0]["displayName"], "My Pixel");
    assert_eq!(json["items"][0]["state"], "succeeded");
  }
}
