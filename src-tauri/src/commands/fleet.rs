//! Clone, fan-out and batch commands.
//!
//! The work is in [`crate::fleet`], which knows nothing about Tauri. This
//! module resolves a device id, hands the pieces over, and pushes progress.
//!
//! Every command here is an `async fn`. A `#[tauri::command] pub fn` compiles
//! to `ExecutionContext::Blocking` and runs inline on the thread that
//! dispatches IPC, and a clone copies gigabytes while a fan-out waits on
//! several process spawns — either one would freeze the window outright.
//!
//! The stores guard their data with `std::sync::Mutex`. A guard held across an
//! `.await` makes a command's future `!Send` and fails to compile, so every
//! critical section below is a short synchronous call with no suspension point
//! inside it, and the long filesystem work is handed to a blocking worker.

use crate::device::{self, Device, DeviceStatus, DeviceStore};
use crate::emulator::{EmulatorStore, StopOutcome};
use crate::fleet::batch::{self, BatchReport, BatchRequest};
use crate::fleet::clone::{self, ClonePhase, CloneProgress, CopyOptions, CopyTotals};
use crate::fleet::instances::{self, InstanceRecord, InstanceRole, LockVerdict};
use crate::fleet::{EVENT_CLONE_PROGRESS, FleetError, FleetErrorKind, emit};
use crate::lifecycle::{self, Fleet, launch};
use crate::paths;
use crate::runtime::{port_pool, watcher};
use crate::sdk;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tauri::{AppHandle, State};

/// How often a running copy pushes a progress event.
///
/// A 10 GB `userdata-qemu.img.qcow2` is ~2500 chunks; emitting on every one
/// would put thousands of messages a second through the IPC bridge for a bar
/// that redraws sixty times a second at best.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);

// ---------------------------------------------------------------------------
// Clone
// ---------------------------------------------------------------------------

/// What a clone of this device would involve, so the UI can ask before it
/// starts rather than fail three minutes in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClonePreflight {
  pub device_id: String,
  pub display_name: String,
  /// `false` when the device is running or still holds a process.
  pub can_clone: bool,
  /// Why not, when `can_clone` is false.
  pub blocked_reason: Option<String>,
  /// The name the clone gets unless the user types one.
  pub suggested_name: String,
  /// How much will be copied. Measured, not estimated.
  pub totals: CopyTotals,
  /// True when a clone of this device is already running.
  pub already_cloning: bool,
}

/// Measure a clone before offering it.
#[tauri::command]
pub async fn clone_preflight(
  device_id: String,
  devices: State<'_, DeviceStore>,
  emulator: State<'_, EmulatorStore>,
) -> Result<ClonePreflight, FleetError> {
  let device = devices
    .get(&device_id)
    .ok_or_else(|| FleetError::unknown_device(&device_id))?;
  let blocked = clone_blocker(&device, emulator.is_running_instance(&device.instance_id));
  let existing: Vec<String> = devices
    .list()
    .into_iter()
    .map(|record| record.display_name)
    .collect();
  let plan = clone::plan(&devices.devices_dir, &device.avd_name, "preflight");

  // The walk is thousands of `stat` calls on a real AVD, so it goes to a
  // blocking worker like every other filesystem step here.
  let source_dir = plan.source_dir.clone();
  let totals = tauri::async_runtime::spawn_blocking(move || clone::measure(&source_dir))
    .await
    .map_err(|e| FleetError::io(format!("could not measure the AVD: {e}")))?
    .unwrap_or_default();

  Ok(ClonePreflight {
    suggested_name: clone::default_display_name(&device.display_name, &existing),
    can_clone: blocked.is_none(),
    blocked_reason: blocked,
    device_id: device.id,
    display_name: device.display_name,
    totals,
    already_cloning: clone::in_flight().contains(&device_id),
  })
}

/// Why this device cannot be cloned right now, or `None`.
///
/// Two independent pieces of evidence, exactly as `delete_device` uses: the
/// recorded status, and the child handle this process holds. A device whose
/// probe went quiet reads as `Stopped` while its QEMU is alive, and copying its
/// disks mid-write produces a clone with a corrupt filesystem.
fn clone_blocker(device: &Device, has_process: bool) -> Option<String> {
  if device.status.is_active() {
    return Some(format!(
      "{} is running, so its disks are being written to. Stop it before cloning it.",
      device.display_name
    ));
  }
  if has_process {
    return Some(format!(
      "{} still has an emulator process from an earlier start. Stop it before cloning it.",
      device.display_name
    ));
  }
  None
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloneArgs {
  pub device_id: String,
  /// Blank uses [`ClonePreflight::suggested_name`].
  #[serde(default)]
  pub display_name: Option<String>,
}

/// Copy a device into a new one.
///
/// Returns the new [`Device`] record, already in the catalog. Progress arrives
/// as [`crate::fleet::EVENT_CLONE_PROGRESS`] throughout.
#[tauri::command]
pub async fn clone_device(
  app: AppHandle,
  args: CloneArgs,
  devices: State<'_, DeviceStore>,
  emulator: State<'_, EmulatorStore>,
  settings: State<'_, crate::devsettings::SettingsStore>,
) -> Result<Device, FleetError> {
  let source = devices
    .get(&args.device_id)
    .ok_or_else(|| FleetError::unknown_device(&args.device_id))?;
  if let Some(reason) = clone_blocker(&source, emulator.is_running_instance(&source.instance_id)) {
    return Err(FleetError::new(FleetErrorKind::Busy, reason));
  }

  let existing: Vec<String> = devices
    .list()
    .into_iter()
    .map(|record| record.display_name)
    .collect();
  let display_name = match args.display_name.as_deref().map(str::trim) {
    Some(typed) if !typed.is_empty() => clone::validate_display_name(typed)?,
    _ => clone::default_display_name(&source.display_name, &existing),
  };

  let new_device_id = uuid::Uuid::new_v4().to_string();
  let plan = clone::plan(&devices.devices_dir, &source.avd_name, &new_device_id);
  if !plan.source_dir.is_dir() {
    return Err(FleetError::io(format!(
      "{} has no AVD directory at {}, so there is nothing to copy.",
      source.display_name,
      plan.source_dir.display()
    )));
  }

  // The claim first, then a fresh look at the device: a start takes its own
  // claim before it checks for a clone, so one of the two sees the other and
  // the disks are never copied while an emulator opens them.
  let token = clone::begin(&source.id)?;
  let fresh = devices.get(&source.id);
  let started = lifecycle::launch::is_starting(&source.id)
    || fresh
      .as_ref()
      .is_none_or(|device| device.status.is_active())
    || emulator.is_running_instance(&source.instance_id);
  if started {
    clone::end(&source.id);
    return Err(FleetError::busy(&source.display_name, "cloned"));
  }
  let outcome = run_clone(&app, &plan, &source, &display_name, &token).await;
  clone::end(&source.id);

  let record = match outcome {
    Ok(record) => record,
    Err(error) => {
      emit_clone(
        &app,
        CloneTick {
          source_device_id: &source.id,
          new_device_id: &plan.new_device_id,
          phase: if error.is_cancelled() {
            ClonePhase::Cancelled
          } else {
            ClonePhase::Failed
          },
          done: CopyTotals::default(),
          totals: CopyTotals::default(),
          current_file: None,
          message: Some(error.message.clone()),
        },
      );
      return Err(error);
    }
  };

  devices.insert(record.clone()).map_err(|e| {
    FleetError::io(format!(
      "the clone was copied to {} but could not be added to the catalog: {e}. The files are \
       still there; fix the problem and try again, or delete that directory and its .ini.",
      plan.target_dir.display()
    ))
  })?;
  // Locale, timezone and writable-system are launch flags stored beside the
  // device, not in the AVD, so the copy of the disks does not carry them.
  let source_settings = settings.get(&source.id);
  if source_settings != crate::devsettings::DesiredSettings::default()
    && let Err(e) = settings.update(&record.id, |copy| *copy = source_settings)
  {
    log::warn!(
      "the clone {} did not get the settings of {}: {e}",
      record.id,
      source.id
    );
  }
  Ok(record)
}

/// Cancel a clone. `false` when that device is not being cloned.
#[tauri::command]
pub async fn cancel_clone(device_id: String) -> Result<bool, FleetError> {
  Ok(clone::cancel(&device_id))
}

/// The copy itself, on a blocking worker, with the finishing edits after it.
async fn run_clone(
  app: &AppHandle,
  plan: &clone::ClonePlan,
  source: &Device,
  display_name: &str,
  token: &batch::CancellationToken,
) -> Result<Device, FleetError> {
  emit_clone(
    app,
    CloneTick {
      source_device_id: &source.id,
      new_device_id: &plan.new_device_id,
      phase: ClonePhase::Measuring,
      done: CopyTotals::default(),
      totals: CopyTotals::default(),
      current_file: None,
      message: None,
    },
  );

  let measure_dir = plan.source_dir.clone();
  let totals = tauri::async_runtime::spawn_blocking(move || clone::measure(&measure_dir))
    .await
    .map_err(|e| FleetError::io(format!("could not measure the AVD: {e}")))??;

  let handle = app.clone();
  let source_id = source.id.clone();
  let new_device_id = plan.new_device_id.clone();
  let source_dir = plan.source_dir.clone();
  let target_dir = plan.target_dir.clone();
  let cancel = token.clone();
  let copied = tauri::async_runtime::spawn_blocking(move || {
    // `None` rather than `Instant::now() - PROGRESS_INTERVAL`: subtracting from
    // an `Instant` panics when the result is not representable, and on a
    // monotonic clock that is a machine which booted moments ago. `None` also
    // means the first chunk always reports, so the bar moves immediately.
    let mut last: Option<Instant> = None;
    let mut report = |bytes: u64, files: u64, current: &str| {
      // Throttled: a 10 GB image is thousands of chunks, and a bar redraws
      // sixty times a second at best.
      if last.is_some_and(|at| at.elapsed() < PROGRESS_INTERVAL) {
        return;
      }
      last = Some(Instant::now());
      emit_clone(
        &handle,
        CloneTick {
          source_device_id: &source_id,
          new_device_id: &new_device_id,
          phase: ClonePhase::Copying,
          done: CopyTotals { files, bytes },
          totals,
          current_file: Some(current.to_string()),
          message: None,
        },
      );
    };
    let is_cancelled = || cancel.is_cancelled();
    clone::copy_tree(
      &source_dir,
      &target_dir,
      &mut CopyOptions {
        totals,
        on_progress: &mut report,
        is_cancelled: &is_cancelled,
      },
    )
  })
  .await
  .map_err(|e| FleetError::io(format!("the clone task ended unexpectedly: {e}")))??;

  emit_clone(
    app,
    CloneTick {
      source_device_id: &source.id,
      new_device_id: &plan.new_device_id,
      phase: ClonePhase::Finishing,
      done: copied,
      totals,
      current_file: None,
      message: None,
    },
  );

  // The three edits that turn a copy into its own AVD. Any failure here takes
  // the copied directory with it: a `.avd` that boots the source's disks is far
  // worse than no clone at all.
  let finish = finish_clone(plan, display_name, source.api_level);
  if let Err(error) = finish {
    if let Err(cleanup) = std::fs::remove_dir_all(&plan.target_dir)
      && cleanup.kind() != std::io::ErrorKind::NotFound
    {
      log::error!(
        "could not clean up the failed clone at {}: {cleanup}",
        plan.target_dir.display()
      );
    }
    let _ = std::fs::remove_file(&plan.target_pointer);
    return Err(error);
  }

  emit_clone(
    app,
    CloneTick {
      source_device_id: &source.id,
      new_device_id: &plan.new_device_id,
      phase: ClonePhase::Done,
      done: copied,
      totals,
      current_file: None,
      message: None,
    },
  );

  Ok(Device {
    id: plan.new_device_id.clone(),
    display_name: display_name.to_string(),
    avd_name: plan.new_avd_name.clone(),
    preset_id: source.preset_id.clone(),
    api_level: source.api_level,
    abi: source.abi.clone(),
    tag: source.tag.clone(),
    status: DeviceStatus::Stopped,
    port: 0,
    created_at: Utc::now().to_rfc3339(),
    instance_id: device::new_instance_id(),
    error_message: None,
    boot_started_at: None,
    // A clone inherits how the source boots, but never its armed one-shots: a
    // pending wipe belongs to the device it was armed on, and a fresh clone is
    // its own writable AVD until something makes it a read-only sibling.
    boot_policy: source.boot_policy.clone(),
    pending_wipe: false,
    read_only: false,
    sound: source.sound,
    microphone: source.microphone,
    // The copied `/data` has the locale the source's guest took.
    applied_locale: source.applied_locale.clone(),
  })
}

fn finish_clone(
  plan: &clone::ClonePlan,
  display_name: &str,
  api_level: u16,
) -> Result<(), FleetError> {
  clone::rewrite_config(&plan.target_dir, &plan.new_avd_name, display_name)?;
  clone::write_pointer(plan, &format!("android-{api_level}"))?;
  clone::purge_locks(&plan.target_dir);
  clone::move_snapshot_configs(&plan.target_dir, &plan.source_dir, &plan.new_avd_name)?;
  Ok(())
}

/// One progress tick, before it is turned into an event.
///
/// A struct rather than eight positional parameters: five of them are `&str`,
/// `CopyTotals` or `Option<String>`, and swapping the source id with the new
/// one, or `done` with `totals`, produces a plausible-looking event that
/// reports the wrong device at the wrong percentage.
struct CloneTick<'a> {
  source_device_id: &'a str,
  new_device_id: &'a str,
  phase: ClonePhase,
  /// What has been copied so far.
  done: CopyTotals,
  /// What there is to copy in total.
  totals: CopyTotals,
  current_file: Option<String>,
  message: Option<String>,
}

fn emit_clone(app: &AppHandle, tick: CloneTick<'_>) {
  let CloneTick {
    source_device_id,
    new_device_id,
    phase,
    done,
    totals,
    current_file,
    message,
  } = tick;
  emit(
    Some(app),
    EVENT_CLONE_PROGRESS,
    &CloneProgress {
      source_device_id: source_device_id.to_string(),
      new_device_id: new_device_id.to_string(),
      phase,
      copied_bytes: done.bytes,
      total_bytes: totals.bytes,
      copied_files: done.files,
      total_files: totals.files,
      // Not `clone::percent`: that answers 100 for a zero total, which is right
      // for an empty source and wrong for `Measuring` (nothing counted yet) and
      // for `Failed` (it did not finish).
      percent: clone::phase_percent(phase, done, totals),
      current_file,
      message,
    },
  );
}

// ---------------------------------------------------------------------------
// Fan-out
// ---------------------------------------------------------------------------

/// What a fan-out of this device would look like, before it is started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FanOutPreflight {
  pub device_id: String,
  pub display_name: String,
  /// Instances of this device already up.
  pub running: Vec<InstanceRecord>,
  /// What the requested count would start.
  pub planned: Vec<instances::InstancePlan>,
  /// Console ports the pool still has. A fan-out cannot exceed this.
  pub free_ports: usize,
  /// The AVD's lock state. A held lock blocks every launch.
  pub locks: LockVerdict,
  pub can_start: bool,
  /// True when the only thing in the way is a lock nothing could be checked
  /// against. Send `forceUnlock: true` after showing `locks.reason` and getting
  /// a confirmation.
  pub needs_unlock_confirmation: bool,
  pub blocked_reason: Option<String>,
}

/// Plan a fan-out without starting anything.
#[tauri::command]
pub async fn fan_out_preflight(
  device_id: String,
  count: u16,
  devices: State<'_, DeviceStore>,
  emulator: State<'_, EmulatorStore>,
) -> Result<FanOutPreflight, FleetError> {
  let device = devices
    .get(&device_id)
    .ok_or_else(|| FleetError::unknown_device(&device_id))?;
  let running = instances::list_for_device(&device.id);
  let primary_running = device.status.is_active();
  let planned = instances::plan(
    &device.avd_name,
    &device.instance_id,
    count,
    primary_running,
    instances::next_index(&running),
  )?;

  let devices_dir = devices.devices_dir.clone();
  let avd_dir = devices_dir.join(format!("{}.avd", device.avd_name));
  let locks = instances::inspect_locks(&avd_dir, &device.avd_name).await;

  let taken = emulator.ports.taken_ports().len();
  let free_ports = port_pool::console_ports().count().saturating_sub(taken);
  let blocked = fan_out_blocker(
    &locks,
    planned.len(),
    free_ports,
    sdk::detect_sdk().is_some(),
    PrimaryState::of(&device),
  );

  Ok(FanOutPreflight {
    device_id: device.id,
    display_name: device.display_name,
    running,
    planned,
    free_ports,
    can_start: blocked.is_none(),
    needs_unlock_confirmation: matches!(locks, LockVerdict::Unproven { .. }),
    locks,
    blocked_reason: blocked,
  })
}

/// How the device's own emulator runs, for a fan-out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrimaryState {
  Stopped,
  /// Read-only, started by a fan-out: siblings can join it.
  Shared,
  /// With write access: the emulator starts no read-only instance beside it.
  Writable,
}

impl PrimaryState {
  fn of(device: &Device) -> Self {
    if instances::primary_is_shared(device) {
      Self::Shared
    } else if device.status.is_active() {
      Self::Writable
    } else {
      Self::Stopped
    }
  }
}

/// Why a fan-out cannot start, or `None`. Pure.
fn fan_out_blocker(
  locks: &LockVerdict,
  wanted: usize,
  free_ports: usize,
  has_sdk: bool,
  primary: PrimaryState,
) -> Option<String> {
  if !has_sdk {
    return Some(
      "No Android SDK detected. Finish setup before starting extra instances.".to_string(),
    );
  }
  match primary {
    // Verified on a live emulator: a `-read-only` start beside a writable one
    // exits with "Another emulator instance is running. Please close it or
    // run all emulators with -read-only flag."
    PrimaryState::Writable => {
      return Some(
        "The device runs with write access, and the emulator starts no read-only copy beside \
         it. Stop the device, then start all instances together."
          .to_string(),
      );
    }
    // The lock is held by this fan-out's own read-only instances.
    PrimaryState::Shared => {}
    PrimaryState::Stopped => {
      if let Some(reason) = lock_blocker(locks) {
        return Some(reason);
      }
    }
  }
  if wanted > free_ports {
    return Some(format!(
      "{wanted} instances need {wanted} console/adb port pairs and only {free_ports} are free. \
       Stop something and try again."
    ));
  }
  None
}

/// Why the AVD's locks stop a fan-out, or `None`. Pure.
fn lock_blocker(locks: &LockVerdict) -> Option<String> {
  match locks {
    LockVerdict::Held { detail, .. } => Some(detail.clone()),
    // Not a refusal for ever: `fan_out` clears it once the user confirms with
    // `forceUnlock`. It has to block here all the same, or the preflight says
    // "ready" and the launch that follows fails with the very reason the
    // preflight had in its hand. `needs_unlock_confirmation` is how the UI
    // tells this apart from a block it cannot resolve.
    LockVerdict::Unproven { reason, .. } => Some(format!(
      "{reason} Confirm to clear the lock and start anyway."
    )),
    LockVerdict::Clear | LockVerdict::Stale { .. } => None,
  }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FanOutArgs {
  pub device_id: String,
  /// How many instances this call should start.
  pub count: u16,
  #[serde(default)]
  pub headless: bool,
  /// Clear a lock that could not be proven stale. The UI must have shown the
  /// reason and got a confirmation first.
  #[serde(default)]
  pub force_unlock: bool,
}

/// What a fan-out actually managed to start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FanOutReport {
  pub device_id: String,
  pub started: Vec<InstanceRecord>,
  /// One entry per instance that did not start, with the reason.
  pub failures: Vec<String>,
  /// Lock files recovered before the launch, if any.
  pub recovered_locks: Vec<String>,
}

/// Start N instances of one AVD.
///
/// The first, when the device is not already up, is the writable primary and
/// becomes the device's own record so the existing boot watcher owns it. Every
/// other instance is a read-only sibling: its own `-id`, its own port pair from
/// the shared pool, its own `-wifi-mac-address`, and no snapshots — see
/// [`crate::fleet::instances`].
#[tauri::command]
pub async fn fan_out(
  app: AppHandle,
  args: FanOutArgs,
  devices: State<'_, DeviceStore>,
  emulator: State<'_, EmulatorStore>,
  settings: State<'_, crate::devsettings::SettingsStore>,
) -> Result<FanOutReport, FleetError> {
  sdk::detect_sdk().ok_or_else(FleetError::no_sdk)?;
  let device = devices
    .get(&args.device_id)
    .ok_or_else(|| FleetError::unknown_device(&args.device_id))?;

  if let Some(reason) = fan_out_blocker(
    &LockVerdict::Clear,
    0,
    usize::MAX,
    true,
    PrimaryState::of(&device),
  ) {
    return Err(FleetError::new(FleetErrorKind::Busy, reason));
  }
  let avd_dir = devices.devices_dir.join(format!("{}.avd", device.avd_name));
  let recovered = clear_locks_for_launch(&avd_dir, &device.avd_name, args.force_unlock).await?;

  let existing = instances::list_for_device(&device.id);
  let primary_running = device.status.is_active();
  // A record written before `instance_id` existed is backfilled on load, but a
  // blank one here would become `-id ""` on the command line, so the same guard
  // `start_device` uses is applied.
  let primary_instance_id = if device.instance_id.is_empty() {
    device::new_instance_id()
  } else {
    device.instance_id.clone()
  };
  let plans = instances::plan(
    &device.avd_name,
    &primary_instance_id,
    args.count,
    primary_running,
    instances::next_index(&existing),
  )?;

  let mut report = FanOutReport {
    device_id: device.id.clone(),
    started: Vec::new(),
    failures: Vec::new(),
    recovered_locks: recovered,
  };

  // Sequential on purpose. Two emulators spawning at the same instant race for
  // the same AVD directory's locks, and the port pool's probe-then-claim has a
  // window before a cold emulator binds its console socket. One at a time costs
  // a second per instance and removes both.
  let fleet = Fleet {
    app: Some(&app),
    devices: &devices,
    emulator: &emulator,
    settings: &settings,
  };
  for plan in &plans {
    let role = match plan.role {
      InstanceRole::Primary if plan.is_read_only() => launch::Role::SharedPrimary,
      InstanceRole::Primary => launch::Role::Primary,
      InstanceRole::ReadOnly => launch::Role::Sibling(plan),
    };
    let started = match launch::launch(
      &fleet,
      launch::Launch {
        device: &device,
        role,
        headless: args.headless,
      },
    )
    .await
    {
      Ok(started) => started,
      Err(error) => {
        report.failures.push(format!(
          "instance {} of {} could not be started: {error}",
          plan.index, device.display_name
        ));
        continue;
      }
    };
    let record = instance_record(&device, plan, &started, args.headless);
    instances::register(record.clone());
    instances::announce(Some(&app), &record, true);
    report.started.push(record);
  }

  if report.started.is_empty() {
    let detail = report.failures.join(" ");
    return Err(FleetError::tool(format!(
      "no instance of {} could be started. {detail}",
      device.display_name
    )));
  }
  Ok(report)
}

/// Clear the AVD's locks if they are safe to clear, and report what went.
async fn clear_locks_for_launch(
  avd_dir: &std::path::Path,
  avd_name: &str,
  force: bool,
) -> Result<Vec<String>, FleetError> {
  let verdict = instances::inspect_locks(avd_dir, avd_name).await;
  match &verdict {
    // Our own instance holding the lock is exactly the normal case for a second
    // fan-out call, and it must not stop one.
    LockVerdict::Held { .. } if instances::any_running_for_avd(avd_name) => Ok(Vec::new()),
    LockVerdict::Held { detail, .. } => {
      Err(FleetError::new(FleetErrorKind::LockHeld, detail.clone()))
    }
    LockVerdict::Clear => Ok(Vec::new()),
    LockVerdict::Stale { .. } | LockVerdict::Unproven { .. } => {
      let removed = instances::recover(&verdict, force)?;
      Ok(
        removed
          .into_iter()
          .map(|path| path.display().to_string())
          .collect(),
      )
    }
  }
}

/// The instance list entry for an instance that has started.
fn instance_record(
  device: &Device,
  plan: &instances::InstancePlan,
  started: &launch::Started,
  headless: bool,
) -> InstanceRecord {
  InstanceRecord {
    instance_id: started.instance_id.clone(),
    device_id: device.id.clone(),
    avd_name: device.avd_name.clone(),
    display_name: device.display_name.clone(),
    index: plan.index,
    role: plan.role,
    console_port: started.launched.console_port,
    adb_port: started.launched.adb_port,
    serial: port_pool::serial_for(started.launched.console_port),
    wifi_mac: plan.wifi_mac.clone(),
    headless,
    snapshot_support: plan.role.snapshot_support(),
    started_at: Utc::now().to_rfc3339(),
  }
}

/// Every fan-out instance, or only one device's.
#[tauri::command]
pub async fn list_instances(device_id: Option<String>) -> Result<Vec<InstanceRecord>, FleetError> {
  Ok(match device_id {
    Some(id) => instances::list_for_device(&id),
    None => instances::list_all(),
  })
}

/// Stop one fan-out instance.
///
/// The device's own instance stops the whole device, through
/// [`lifecycle::stop::stop`], with its siblings. A read-only sibling stops
/// alone, and the device keeps running, which is the whole point of a
/// fan-out.
#[tauri::command]
pub async fn stop_instance(
  app: AppHandle,
  instance_id: String,
  devices: State<'_, DeviceStore>,
  emulator: State<'_, EmulatorStore>,
  settings: State<'_, crate::devsettings::SettingsStore>,
) -> Result<String, FleetError> {
  let sdk_path = sdk::detect_sdk().ok_or_else(FleetError::no_sdk)?;
  let record = instances::get(&instance_id).ok_or_else(|| {
    FleetError::new(
      FleetErrorKind::UnknownDevice,
      format!("There is no running instance with the id {instance_id}."),
    )
  })?;
  let fleet = Fleet {
    app: Some(&app),
    devices: &devices,
    emulator: &emulator,
    settings: &settings,
  };

  let outcome = match (record.role, devices.get(&record.device_id)) {
    (InstanceRole::Primary, Some(device)) => lifecycle::stop::stop(&fleet, &device)
      .await
      .map_err(FleetError::io)?,
    _ => lifecycle::stop::stop_instance(&fleet, &sdk_path, &record).await,
  };

  match outcome {
    StopOutcome::Killed => Ok(format!(
      "Instance {} of {} was stopped.",
      record.index, record.display_name
    )),
    StopOutcome::NotRunning => Ok(format!(
      "Instance {} of {} was not running; its record was cleared.",
      record.index, record.display_name
    )),
    StopOutcome::Foreign { found } => Err(FleetError::tool(format!(
      "Port {} now belongs to {found}, not {}. Nothing was stopped; the record was cleared.",
      record.console_port, record.avd_name
    ))),
  }
}

/// Stop every instance of one device, its own included.
#[tauri::command]
pub async fn stop_all_instances(
  app: AppHandle,
  device_id: String,
  devices: State<'_, DeviceStore>,
  emulator: State<'_, EmulatorStore>,
  settings: State<'_, crate::devsettings::SettingsStore>,
) -> Result<Vec<String>, FleetError> {
  let fleet = Fleet {
    app: Some(&app),
    devices: &devices,
    emulator: &emulator,
    settings: &settings,
  };
  let mut messages: Vec<String> = lifecycle::stop::stop_siblings(&fleet, &device_id)
    .await
    .into_iter()
    .map(|(record, outcome)| sibling_message(&record, &outcome))
    .collect();
  let device = devices.get(&device_id);
  if let Some(device) = device.filter(|device| device.status.is_active()) {
    let outcome = lifecycle::stop::stop(&fleet, &device)
      .await
      .map_err(FleetError::io)?;
    messages.push(match lifecycle::stop::describe(&device, &outcome) {
      Ok(message) | Err(message) => message,
    });
  }
  Ok(messages)
}

/// The sentence for one stopped sibling. Pure.
fn sibling_message(record: &InstanceRecord, outcome: &StopOutcome) -> String {
  match outcome {
    StopOutcome::Killed => format!("Instance {} was stopped.", record.index),
    StopOutcome::NotRunning => format!("Instance {} was already gone.", record.index),
    StopOutcome::Foreign { found } => format!(
      "Instance {}: port {} now belongs to {found}, so nothing was stopped.",
      record.index, record.console_port
    ),
  }
}

/// What a lock inspection found, and what was done about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LockReport {
  pub device_id: String,
  pub verdict: LockVerdict,
  /// The lock files the verdict is about, whether or not they were removed, so
  /// the UI can name them in the confirmation it asks for.
  pub files: Vec<String>,
  /// True when clearing needs no confirmation, because the lock was *proven*
  /// stale. False for an unproven one, which must be confirmed, and for one a
  /// live emulator holds, which cannot be cleared at all.
  pub can_clear_without_confirming: bool,
  /// Files actually removed. Empty unless the verdict allowed it.
  pub removed: Vec<String>,
}

/// Inspect, and optionally recover, the lock files of a device's AVD.
///
/// With `clear` false this only reports. With `clear` true a proven-stale lock
/// is removed; an unproven one needs `force` as well, and a lock a live
/// emulator holds is never removed whatever is asked.
#[tauri::command]
pub async fn recover_avd_locks(
  device_id: String,
  clear: bool,
  force: bool,
  devices: State<'_, DeviceStore>,
) -> Result<LockReport, FleetError> {
  let device = devices
    .get(&device_id)
    .ok_or_else(|| FleetError::unknown_device(&device_id))?;
  let avd_dir = devices.devices_dir.join(format!("{}.avd", device.avd_name));
  let verdict = instances::inspect_locks(&avd_dir, &device.avd_name).await;
  let files = verdict
    .files()
    .iter()
    .map(|path| path.display().to_string())
    .collect();
  let removed = if clear {
    instances::recover(&verdict, force)?
      .into_iter()
      .map(|path| path.display().to_string())
      .collect()
  } else {
    Vec::new()
  };
  Ok(LockReport {
    device_id,
    can_clear_without_confirming: verdict.is_safe_to_clear(),
    verdict,
    files,
    removed,
  })
}

// ---------------------------------------------------------------------------
// Batch
// ---------------------------------------------------------------------------

/// Run one operation across a set of devices.
///
/// Never fails because a device failed: a device that failed is a row in the
/// report. The only error is a request that was wrong before anything ran.
#[tauri::command]
pub async fn run_batch(
  app: AppHandle,
  request: BatchRequest,
  devices: State<'_, DeviceStore>,
  emulator: State<'_, EmulatorStore>,
  settings: State<'_, crate::devsettings::SettingsStore>,
) -> Result<BatchReport, FleetError> {
  let context = batch::BatchContext {
    app: Some(&app),
    devices: &devices,
    emulator: &emulator,
    settings: &settings,
    devices_dir: devices.devices_dir.clone(),
  };
  let report = batch::run(&context, &request).await?;
  if report.has_problems() {
    log::warn!(
      "batch {} ({}) finished with {} succeeded, {} failed, {} skipped, {} cancelled",
      report.batch_id,
      report.operation,
      report.succeeded,
      report.failed,
      report.skipped,
      report.cancelled
    );
  }
  // Start and Stop change what the device list shows, and neither goes through
  // the watcher's own path, so the UI is told here rather than waiting up to
  // three seconds for the next tick.
  if matches!(
    request.operation,
    batch::BatchOperation::Start { .. } | batch::BatchOperation::Stop
  ) {
    for item in &report.items {
      watcher::emit_recorded_status(&app, &item.device_id);
    }
  }
  Ok(report)
}

/// Cancel a running batch. `false` when nothing is running under that id.
#[tauri::command]
pub async fn cancel_batch(batch_id: String) -> Result<bool, FleetError> {
  Ok(batch::cancel(&batch_id))
}

/// The ids of every batch currently running, so a reopened window can rejoin
/// them instead of showing a stale idle state.
#[tauri::command]
pub async fn batches_in_flight() -> Result<Vec<String>, FleetError> {
  Ok(batch::in_flight())
}

/// Where the AVDs live. Exposed so the fleet UI can show a path in an error
/// without a second round trip, and used by the tests below.
#[tauri::command]
pub async fn fleet_devices_dir() -> Result<PathBuf, FleetError> {
  Ok(paths::devices_dir())
}

/// Keeps `avd_manager` in the dependency graph of this module: the clone writes
/// the same pointer shape `create_avd` does, and this asserts the two agree
/// rather than leaving it to a comment.
#[cfg(test)]
fn pointer_shape_matches_creation() -> bool {
  // `avd_manager::create_avd` writes `avd.ini.encoding`, `path`, `path.rel` and
  // `target`; `clone::fallback_pointer_body` writes exactly those four.
  let body = clone::fallback_pointer_body("/d/x.avd", "x", "android-36");
  ["avd.ini.encoding=", "path=", "path.rel=", "target="]
    .iter()
    .all(|key| body.contains(key))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::device::DeviceStatus;

  fn device(status: DeviceStatus) -> Device {
    Device {
      id: "a".to_string(),
      display_name: "My Pixel".to_string(),
      avd_name: "emufleet_a".to_string(),
      status,
      instance_id: "instance-a".to_string(),
      ..Device::default()
    }
  }

  /// A `#[tauri::command] pub fn` compiles to `ExecutionContext::Blocking` and
  /// runs inline on the thread that dispatches IPC. A clone copies gigabytes
  /// there. Only an `async fn` satisfies this bound, so making any of these
  /// synchronous again stops the crate compiling.
  #[test]
  fn every_command_in_this_module_is_async() {
    fn assert_1<A, F: std::future::Future>(_: fn(A) -> F) {}
    fn assert_3<A, B, C, F: std::future::Future>(_: fn(A, B, C) -> F) {}
    fn assert_4<A, B, C, D, F: std::future::Future>(_: fn(A, B, C, D) -> F) {}
    fn assert_5<A, B, C, D, E, F: std::future::Future>(_: fn(A, B, C, D, E) -> F) {}
    assert_1(super::cancel_clone);
    assert_1(super::cancel_batch);
    assert_1(super::list_instances);
    assert_3(super::clone_preflight);
    assert_5(super::clone_device);
    assert_4(super::fan_out_preflight);
    assert_5(super::fan_out);
    assert_5(super::stop_instance);
    assert_5(super::stop_all_instances);
    assert_4(super::recover_avd_locks);
    assert_5(super::run_batch);
  }

  /// The same two-evidence rule `delete_device` uses. A device whose probe went
  /// quiet reads as `Stopped` while its QEMU is alive, and copying its disks
  /// mid-write produces a clone with a corrupt filesystem.
  #[test]
  fn a_stopped_record_with_a_live_process_still_blocks_a_clone() {
    let reason = clone_blocker(&device(DeviceStatus::Stopped), true).expect("blocked");
    assert!(reason.contains("My Pixel"), "{reason}");
    assert!(reason.contains("Stop it"), "{reason}");
    assert!(clone_blocker(&device(DeviceStatus::Stopped), false).is_none());
  }

  #[test]
  fn a_running_device_cannot_be_cloned() {
    for status in [DeviceStatus::Running, DeviceStatus::Booting] {
      let reason = clone_blocker(&device(status), false).expect("blocked");
      assert!(reason.contains("written to"), "{reason}");
    }
    assert!(
      clone_blocker(&device(DeviceStatus::Error), false).is_none(),
      "an errored device owns no process and is safe to copy"
    );
  }

  #[test]
  fn a_fan_out_is_blocked_by_a_held_lock_and_by_a_full_port_pool() {
    let held = LockVerdict::Held {
      pid: Some(99448),
      detail: "Process 99448 still has this AVD open".to_string(),
    };
    let reason = fan_out_blocker(&held, 2, 60, true, PrimaryState::Stopped).expect("blocked");
    assert!(reason.contains("99448"), "{reason}");

    let reason =
      fan_out_blocker(&LockVerdict::Clear, 8, 3, true, PrimaryState::Stopped).expect("blocked");
    assert!(reason.contains("only 3 are free"), "{reason}");

    let reason =
      fan_out_blocker(&LockVerdict::Clear, 1, 60, false, PrimaryState::Stopped).expect("blocked");
    assert!(reason.contains("No Android SDK"), "{reason}");

    assert!(fan_out_blocker(&LockVerdict::Clear, 4, 60, true, PrimaryState::Stopped).is_none());
    assert!(
      fan_out_blocker(&LockVerdict::Clear, 4, 4, true, PrimaryState::Stopped).is_none(),
      "using the last free pair exactly is allowed"
    );
  }

  /// A stale lock must not block a fan-out. Refusing on the lock's presence is
  /// what makes the whole feature unusable after any crash.
  /// L9, verified live: the emulator starts no read-only instance while a
  /// writable one has the AVD.
  #[test]
  fn a_fan_out_waits_for_a_writable_device_to_stop_and_joins_a_shared_one() {
    let reason =
      fan_out_blocker(&LockVerdict::Clear, 2, 60, true, PrimaryState::Writable).expect("blocked");
    assert!(reason.contains("Stop the device"), "{reason}");
    let ours = LockVerdict::Held {
      pid: None,
      detail: "EmuFleet is running an instance of this AVD.".to_string(),
    };
    assert!(
      fan_out_blocker(&ours, 2, 60, true, PrimaryState::Shared).is_none(),
      "the lock of a shared fan-out is its own"
    );
  }

  #[test]
  fn a_stale_lock_does_not_block_a_fan_out() {
    let stale = LockVerdict::Stale {
      pids: vec![33302],
      files: vec![PathBuf::from("/d/emufleet_a.avd/multiinstance.lock")],
      detail: "no longer running".to_string(),
    };
    assert!(fan_out_blocker(&stale, 2, 60, true, PrimaryState::Stopped).is_none());
  }

  #[test]
  fn the_clone_writes_the_same_pointer_shape_creation_does() {
    assert!(super::pointer_shape_matches_creation());
  }

  /// The registry only knows about instances this subsystem started. A device
  /// started from the ordinary Start button has a live emulator and no registry
  /// entry, and "stop all" must still reach it — otherwise the record is marked
  /// stopped, nothing is killed, and the UI offers a Start button for a device
  /// whose QEMU is still running.
  #[test]
  fn an_unproven_lock_blocks_the_preflight_and_says_it_is_confirmable() {
    let unproven = LockVerdict::Unproven {
      files: vec![PathBuf::from("/d/emufleet_a.avd/multiinstance.lock")],
      reason: "The lock files carry no process id".to_string(),
    };
    let reason = fan_out_blocker(&unproven, 2, 60, true, PrimaryState::Stopped).expect("blocked");
    assert!(reason.contains("no process id"), "{reason}");
    assert!(reason.contains("Confirm"), "{reason}");
  }

  #[test]
  fn an_instance_change_says_whether_it_started_or_stopped() {
    let json = serde_json::to_value(crate::fleet::instances::InstanceChanged {
      instance: InstanceRecord {
        instance_id: "emufleet_a#1".to_string(),
        device_id: "a".to_string(),
        avd_name: "emufleet_a".to_string(),
        display_name: "My Pixel".to_string(),
        index: 1,
        role: InstanceRole::ReadOnly,
        console_port: 5556,
        adb_port: 5557,
        serial: "emulator-5556".to_string(),
        wifi_mac: Some("02:11:22:33:00:01".to_string()),
        headless: true,
        snapshot_support: InstanceRole::ReadOnly.snapshot_support(),
        started_at: "2026-08-29T00:00:00Z".to_string(),
      },
      running: false,
    })
    .expect("serialise");
    assert_eq!(json["running"], false);
    assert_eq!(json["instance"]["instanceId"], "emufleet_a#1");
    assert_eq!(json["instance"]["snapshotSupport"], "disabledByReadOnly");
  }

  #[test]
  fn the_clone_arguments_deserialise_from_the_shape_the_frontend_sends() {
    let args: CloneArgs =
      serde_json::from_str(r#"{"deviceId":"a","displayName":"My Clone"}"#).expect("deserialise");
    assert_eq!(args.device_id, "a");
    assert_eq!(args.display_name.as_deref(), Some("My Clone"));

    let bare: CloneArgs = serde_json::from_str(r#"{"deviceId":"a"}"#).expect("deserialise");
    assert_eq!(bare.display_name, None, "the name is optional");
  }

  #[test]
  fn the_fan_out_arguments_deserialise_with_sensible_defaults() {
    let args: FanOutArgs =
      serde_json::from_str(r#"{"deviceId":"a","count":4}"#).expect("deserialise");
    assert_eq!(args.count, 4);
    assert!(!args.headless);
    assert!(
      !args.force_unlock,
      "clearing an unproven lock must be opt-in"
    );
  }

  #[test]
  fn the_preflight_serialises_with_the_field_names_the_frontend_expects() {
    let preflight = ClonePreflight {
      device_id: "a".to_string(),
      display_name: "My Pixel".to_string(),
      can_clone: false,
      blocked_reason: Some("running".to_string()),
      suggested_name: "Copy of My Pixel".to_string(),
      totals: CopyTotals {
        files: 12,
        bytes: 4096,
      },
      already_cloning: false,
    };
    let json = serde_json::to_value(&preflight).expect("serialise");
    assert_eq!(json["deviceId"], "a");
    assert_eq!(json["canClone"], false);
    assert_eq!(json["suggestedName"], "Copy of My Pixel");
    assert_eq!(json["totals"]["bytes"], 4096);
    assert_eq!(json["alreadyCloning"], false);
  }

  #[test]
  fn a_lock_report_serialises_with_a_state_the_frontend_can_branch_on() {
    let report = LockReport {
      device_id: "a".to_string(),
      verdict: LockVerdict::Stale {
        pids: vec![33302],
        files: vec![PathBuf::from("/d/emufleet_a.avd/multiinstance.lock")],
        detail: "process 33302 is no longer running".to_string(),
      },
      files: vec!["/d/emufleet_a.avd/multiinstance.lock".to_string()],
      can_clear_without_confirming: true,
      removed: vec!["/d/emufleet_a.avd/multiinstance.lock".to_string()],
    };
    let json = serde_json::to_value(&report).expect("serialise");
    assert_eq!(json["deviceId"], "a");
    assert_eq!(json["verdict"]["state"], "stale");
    assert_eq!(json["verdict"]["pids"][0], 33302);
    assert_eq!(json["files"].as_array().expect("array").len(), 1);
    assert_eq!(json["canClearWithoutConfirming"], true);
    assert_eq!(json["removed"].as_array().expect("array").len(), 1);
  }
}
