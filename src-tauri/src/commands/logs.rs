//! The logs command surface: logcat, bug reports and crash capture.
//!
//! All of the real work lives in [`crate::logs`], which knows nothing about
//! Tauri or the device store. This module is only the glue: turn a device id
//! into a serial that has been **proved** to still be that device, call the
//! service layer, and hand back a serialisable result.
//!
//! # Every command is `async`
//!
//! A `#[tauri::command] pub fn` compiles to `ExecutionContext::Blocking` and
//! runs inline on the thread that dispatches IPC, so one slow call there
//! freezes the window. Every command below is an `async fn`.
//!
//! Two of them — [`start_logcat`] and [`capture_bugreport`] — spawn a child and
//! return immediately; the output arrives on Tauri events. Neither ever waits
//! for the thing it started, which is what makes a bug report that takes
//! minutes tolerable.
//!
//! # Every command re-checks who it is talking to
//!
//! A console port is a lease: the moment a device stops, `emulator-5554`
//! belongs to the next device to start. Before anything is sent,
//! [`crate::adb::serial::resolve_device`] asks the console at that port which
//! AVD it is running and refuses if the answer is not the device the caller
//! named.
//!
//! That check is applied to reads too, and it matters more here than almost
//! anywhere: a logcat aimed at a stale port streams **another device's log** to
//! the user, and a bug report taken from one is a full dump of a device they
//! did not ask about — including its installed packages and accounts. Neither
//! is detectable by looking at the output.
//!
//! The commands that only touch state this process already holds —
//! [`logcat_status`], [`set_logcat_filter`], [`export_logcat`],
//! [`stop_logcat`], [`cancel_bugreport`] — deliberately do **not** re-resolve.
//! They act on a session that was already proved when it started, and making a
//! filter change wait on a console round trip would make the UI feel broken.

use crate::adb::Adb;
use crate::adb::serial::{self, Serial};
use crate::console::{ConsoleTarget, pool};
use crate::device::{Device, DeviceStore};
use crate::logs::LogsError;
use crate::logs::bugreport::{self, TauriBugreportSink};
use crate::logs::crash::{CrashEvent, IceboxSupport};
use crate::logs::logcat::{
  self, DEFAULT_RING_CAPACITY, ExportFormat, ExportOutcome, LogFilter, LogRecord, LogcatSession,
  LogcatStatus, SessionOptions, TauriLogSink,
};
use crate::sdk;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::State;

/// Resolve a device id to an `adb` and a serial proved to belong to it.
async fn target(id: &str, devices: &DeviceStore) -> Result<(Adb, Serial, Device), String> {
  let device = devices.get(id).ok_or_else(|| {
    format!("No device with id {id:?}. It may have been deleted since this view was opened.")
  })?;
  let adb = Adb::detect()?;
  let serial = serial::resolve_device(&adb, &device).await?;
  Ok((adb, serial, device))
}

/// The live session of a device, or its last ended one, or an error naming
/// the device. The flag is true for a live session.
///
/// An ended session still answers: the log after a stop or a crash is the one
/// a user exports.
fn session(id: &str, devices: &DeviceStore) -> Result<(Arc<LogcatSession>, bool), String> {
  logcat::registry().latest(id).ok_or_else(|| {
    LogsError::NoSession {
      device: display_name(id, devices),
    }
    .to_string()
  })
}

/// The name a user would recognise, falling back to the id.
fn display_name(id: &str, devices: &DeviceStore) -> String {
  devices
    .get(id)
    .map(|device| device.display_name)
    .filter(|name| !name.trim().is_empty())
    .unwrap_or_else(|| id.to_string())
}

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

/// A filter as the frontend sends it.
///
/// Levels arrive as their single letter, which is what `logcat` itself uses and
/// what the UI shows, rather than as a serde-tagged enum nobody types.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FilterRequest {
  /// `V`, `D`, `I`, `W`, `E`, `F` or `S`. Case-insensitive.
  pub min_level: Option<String>,
  pub tags: Vec<String>,
  pub pids: Vec<u32>,
  /// Resolved to pids on the device before the filter is built. A package that
  /// is not running contributes no pids, which is not an error — it is the
  /// answer.
  pub packages: Vec<String>,
  pub search: Option<String>,
  /// Whether buffer dividers and unparsable lines survive a field filter.
  /// Defaults to `true`; see [`LogFilter::include_structural`].
  pub include_structural: Option<bool>,
}

/// What a resolved filter turned out to be.
#[derive(Debug, Clone, Serialize)]
pub struct ResolvedFilter {
  pub filter: LogFilter,
  /// Which package resolved to which pids, so the UI can say "com.foo is not
  /// running" rather than silently showing nothing.
  pub packages: Vec<PackagePids>,
}

/// One package and the processes it is running as.
#[derive(Debug, Clone, Serialize)]
pub struct PackagePids {
  pub package: String,
  pub pids: Vec<u32>,
}

impl FilterRequest {
  /// True when building this filter needs to ask the device anything.
  ///
  /// Only a package name does: everything else is already a pid, a tag or a
  /// letter. Checking first is what lets a filter change avoid a console round
  /// trip, and a filter change has to feel instant.
  fn needs_device(&self) -> bool {
    !self.packages.is_empty()
  }

  /// Turn a request into a filter, resolving package names to pids.
  ///
  /// `device` is `None` on the paths that have not proved a serial, which is
  /// allowed only when [`Self::needs_device`] is false.
  async fn resolve(
    self,
    device: Option<(&Adb, &Serial)>,
  ) -> Result<(LogFilter, Vec<PackagePids>), String> {
    let min_level = match self.min_level.as_deref().map(str::trim) {
      None | Some("") => None,
      Some(letter) => Some(logcat::level_from_letter(letter).ok_or_else(|| {
        format!(
          "{letter:?} is not a log priority. Use one of V, D, I, W, E, F or S, the letters logcat \
           itself uses."
        )
      })?),
    };

    let mut pids = self.pids;
    let mut packages = Vec::new();
    for package in self.packages {
      let Some((adb, serial)) = device else {
        return Err(format!(
          "Cannot look up the processes for {package:?} without reaching the device."
        ));
      };
      let found = logcat::resolve_package_pids(adb, serial, &package).await?;
      pids.extend(found.iter().copied());
      packages.push(PackagePids {
        package,
        pids: found,
      });
    }
    pids.sort_unstable();
    pids.dedup();

    Ok((
      LogFilter {
        min_level,
        tags: self.tags,
        pids,
        packages: packages.iter().map(|found| found.package.clone()).collect(),
        search: self.search,
        include_structural: self.include_structural.unwrap_or(true),
      },
      packages,
    ))
  }
}

/// How to start a stream.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct StartLogcatRequest {
  /// `-b` buffers. Empty means logcat's own default,
  /// `main,system,crash,kernel`.
  pub buffers: Vec<String>,
  pub filter: FilterRequest,
  /// Also hand the filter to `logcat` itself, cutting the volume at the source.
  ///
  /// Off by default, and that default is the right one: pushed down, the lines
  /// the filter excludes never arrive, so widening the filter later shows
  /// nothing for the period the narrow one was running. Turn it on for a device
  /// that is genuinely flooding.
  pub push_filter_to_device: bool,
  /// Start at the present rather than replaying the device's ring buffer.
  pub from_now: bool,
  /// Records held in memory. `None` uses [`DEFAULT_RING_CAPACITY`].
  pub buffer_capacity: Option<usize>,
}

// ---------------------------------------------------------------------------
// Responses
// ---------------------------------------------------------------------------

/// What a started stream looks like.
#[derive(Debug, Clone, Serialize)]
pub struct StartedLogcat {
  pub status: LogcatStatus,
  pub resolved: ResolvedFilter,
}

/// The answer to [`set_logcat_filter`].
#[derive(Debug, Clone, Serialize)]
pub struct FilteredLogcat {
  /// The newest matching records from the ring buffer, at most
  /// [`logcat::MAX_FILTER_RECORDS`], so the UI can replace its view outright.
  /// `status.matching` counts all of them.
  pub records: Vec<LogRecord>,
  pub status: LogcatStatus,
  pub resolved: ResolvedFilter,
}

/// The answer to [`list_crashes`].
#[derive(Debug, Clone, Serialize)]
pub struct CrashReport {
  pub device_id: String,
  pub crashes: Vec<CrashEvent>,
  /// Whether the emulator can snapshot itself when an app crashes. See
  /// [`IceboxSupport`] for what `icebox` actually offers and why it is usually
  /// unavailable here.
  pub snapshot_on_crash: IceboxSupport,
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// Start following the device log.
///
/// Returns as soon as `adb logcat` is running. Records arrive on the
/// `logcat-batch` event, crashes on `logcat-crash`, and the end of the stream
/// on `logcat-closed`.
#[tauri::command]
pub async fn start_logcat(
  app: tauri::AppHandle,
  id: String,
  request: StartLogcatRequest,
  devices: State<'_, DeviceStore>,
) -> Result<StartedLogcat, String> {
  if logcat::registry().is_running(&id) {
    return Err(
      LogsError::AlreadyStreaming {
        device: display_name(&id, &devices),
      }
      .to_string(),
    );
  }
  let (adb, serial, device) = target(&id, &devices).await?;
  let (filter, packages) = request.filter.resolve(Some((&adb, &serial))).await?;
  let options = SessionOptions {
    ring_capacity: request.buffer_capacity.unwrap_or(DEFAULT_RING_CAPACITY),
    ..SessionOptions::default()
  };

  let session = logcat::start(
    &adb,
    &serial,
    logcat::StartRequest {
      device_id: &id,
      buffers: &request.buffers,
      filter: filter.clone(),
      push_filter_to_device: request.push_filter_to_device,
      from_now: request.from_now,
      options,
      device: Some(device),
    },
    Arc::new(TauriLogSink::new(app)),
  )
  .map_err(String::from)?;

  Ok(StartedLogcat {
    status: session.status(true).map_err(String::from)?,
    resolved: ResolvedFilter { filter, packages },
  })
}

/// Stop following the device log.
///
/// `false` when nothing was running. Idempotent, because the UI's stop button
/// and a device going away race constantly.
#[tauri::command]
pub async fn stop_logcat(id: String) -> Result<bool, String> {
  Ok(logcat::stop(&id))
}

/// What the stream is doing, and what it has cost so far.
///
/// The counters are the point: `buffered` against `capacity`, `dropped`,
/// `coalesced` and `approx_bytes` are what let a user decide whether to raise
/// the buffer or narrow the filter, instead of guessing.
#[tauri::command]
pub async fn logcat_status(id: String) -> Result<Option<LogcatStatus>, String> {
  match logcat::registry().latest(&id) {
    Some((session, live)) => session.status(live).map(Some).map_err(String::from),
    // Not an error: "is logcat running?" is a question with a `no` answer, and
    // the UI asks it on every mount.
    None => Ok(None),
  }
}

/// Change the host-side filter without restarting anything.
///
/// This is the whole reason filtering happens on this side of the wire: the
/// stream keeps running, the ring buffer already holds the history, and the
/// answer carries the complete matching view so the UI can swap it in at once.
///
/// It does **not** change what `logcat` itself is sending. A filter pushed down
/// at [`start_logcat`] stays pushed down until the stream is restarted, because
/// the lines it excluded were never sent and cannot be recovered.
#[tauri::command]
pub async fn set_logcat_filter(
  id: String,
  filter: FilterRequest,
  devices: State<'_, DeviceStore>,
) -> Result<FilteredLogcat, String> {
  let (session, live) = session(&id, &devices)?;
  // Only a package name needs the device. Everything else is a pid, a tag or a
  // letter, and paying for a console round trip on every keystroke in the
  // search box would make the filter feel broken.
  let (filter, packages) = if filter.needs_device() {
    let (adb, serial, _) = target(&id, &devices).await?;
    filter.resolve(Some((&adb, &serial))).await?
  } else {
    filter.resolve(None).await?
  };

  let records = session.set_filter(filter.clone()).map_err(String::from)?;
  Ok(FilteredLogcat {
    records,
    status: session.status(live).map_err(String::from)?,
    resolved: ResolvedFilter { filter, packages },
  })
}

/// Write the current, filtered view to a file.
///
/// What the user is looking at, not the whole ring: someone who narrowed to one
/// tag in order to send it to a colleague would be surprised by a file
/// containing everything.
///
/// [`ExportOutcome::truncated`] is set when the ring had already evicted
/// records, so a file that is not the whole session says so.
#[tauri::command]
pub async fn export_logcat(
  id: String,
  path: String,
  format: Option<ExportFormat>,
  devices: State<'_, DeviceStore>,
) -> Result<ExportOutcome, String> {
  if path.trim().is_empty() {
    return Err("Choose a file to save the log to.".to_string());
  }
  let (session, _) = session(&id, &devices)?;
  let destination = PathBuf::from(path);
  let format = format.unwrap_or_default();
  // Writing megabytes to disk does not belong on the IPC thread.
  tauri::async_runtime::spawn_blocking(move || {
    logcat::export_session(&session, &destination, format)
  })
  .await
  .map_err(|_| "The export was interrupted before it finished.".to_string())?
  .map_err(String::from)
}

/// Take a bug report.
///
/// Returns as soon as the device has been asked. Progress arrives on the
/// `bugreport-progress` event and the result on `bugreport-finished`; this
/// never waits for the minutes a report can take.
///
/// Progress is real, not a spinner: it comes from `bugreportz -p`, which
/// reports `dumpstate`'s own step count. `adb bugreport` was measured first and
/// prints nothing at all on a pipe — see [`crate::logs::bugreport`].
#[tauri::command]
pub async fn capture_bugreport(
  app: tauri::AppHandle,
  id: String,
  path: String,
  devices: State<'_, DeviceStore>,
) -> Result<String, String> {
  if path.trim().is_empty() {
    return Err("Choose a file to save the bug report to.".to_string());
  }
  if bugreport::registry().is_running(&id) {
    return Err(
      LogsError::BugreportInFlight {
        device: display_name(&id, &devices),
      }
      .to_string(),
    );
  }
  let (adb, serial, _) = target(&id, &devices).await?;
  let destination = PathBuf::from(path);
  let job = bugreport::start(
    &adb,
    &serial,
    &id,
    &destination,
    Arc::new(TauriBugreportSink::new(app)),
  )
  .map_err(String::from)?;
  Ok(job.destination().display().to_string())
}

/// Cancel a bug report.
///
/// `false` when nothing was running.
///
/// This stops the host waiting and stops the pull. It does **not** stop the
/// device: measured here, killing `adb shell bugreportz` leaves `dumpstate`
/// running, and `setprop ctl.stop dumpstate` does not stop it either. The
/// `bugreport-finished` event carries `device_still_working: true` so the UI can
/// say so rather than implying the emulator is idle again.
#[tauri::command]
pub async fn cancel_bugreport(id: String) -> Result<bool, String> {
  Ok(bugreport::cancel(&id))
}

/// A suggested file name for a bug report, matching the shape `dumpstate` uses.
#[tauri::command]
pub async fn suggest_bugreport_filename(
  id: String,
  devices: State<'_, DeviceStore>,
) -> Result<String, String> {
  let name = display_name(&id, &devices);
  Ok(bugreport::suggested_filename(
    &name,
    &chrono::Utc::now().to_rfc3339(),
  ))
}

/// Every crash recognised in the current session, newest last.
///
/// Also answers whether the emulator can snapshot itself on the *next* crash.
/// That pairing is deliberate: `icebox` is only useful before a crash happens,
/// so the place to offer it is the screen where a user is looking at the ones
/// that already have.
///
/// An empty list with no session running is not an error — the honest answer to
/// "what has crashed?" before logcat is started is "nothing has been watched
/// yet", and the UI needs to be able to say that.
#[tauri::command]
pub async fn list_crashes(
  id: String,
  devices: State<'_, DeviceStore>,
) -> Result<CrashReport, String> {
  let crashes = match logcat::registry().latest(&id) {
    Some((session, _)) => session.crashes().map_err(String::from)?,
    None => Vec::new(),
  };
  Ok(CrashReport {
    device_id: id.clone(),
    crashes,
    snapshot_on_crash: icebox_support(&id, &devices).await,
  })
}

/// Ask the console whether it has `icebox`, and pair the answer with how the
/// device was launched.
///
/// Never fails: a console that cannot be reached becomes
/// [`IceboxSupport::Unknown`] with the reason, because "we could not ask" and
/// "it is not supported" are different things and a user acts on them
/// differently.
async fn icebox_support(id: &str, devices: &DeviceStore) -> IceboxSupport {
  let Some(device) = devices.get(id) else {
    return IceboxSupport::Unknown {
      reason: format!("No device with id {id:?}."),
    };
  };
  if device.port == 0 {
    return IceboxSupport::Unknown {
      reason: "The device is not running, so its console cannot be asked.".to_string(),
    };
  }
  let target = ConsoleTarget {
    instance_id: device.instance_id.clone(),
    port: device.port,
    adb_path: sdk::detect_sdk().as_deref().map(sdk::get_adb_path),
  };
  let capabilities = pool().capabilities(&target).await;
  // Read off the record, not a constant. This used to be a hard-coded
  // `false` described as "verified against the tree", which stopped being true
  // when fan-out clones started launching with `-read-only`
  // (`LaunchPlan::new(.., device.read_only, ..)` in `start_device`): on those
  // the console refuses every snapshot, and `icebox` with it.
  icebox_for(&device, &capabilities.verbs)
}

/// The icebox verdict for one device, from its console's verb list.
fn icebox_for(device: &Device, verbs: &std::collections::BTreeSet<String>) -> IceboxSupport {
  IceboxSupport::assess(verbs, device.read_only)
}

// ---------------------------------------------------------------------------
// Shutdown
// ---------------------------------------------------------------------------

/// Stop every stream and cancel every report.
///
/// Called from the app's exit path and whenever a device stops: an `adb logcat`
/// aimed at a serial that has gone away holds a transport open and never
/// returns. Returns how many of each were stopped.
pub fn shutdown_all() -> (usize, usize) {
  (logcat::stop_all(), bugreport::cancel_all())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::adb::parse::LogLevel;
  use crate::device::DeviceStatus;
  use crate::logs::bugreport::BugreportStatus;

  fn store_with(devices: Vec<Device>) -> (DeviceStore, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    for device in devices {
      store.insert(device).expect("insert");
    }
    (store, dir)
  }

  fn running() -> Device {
    Device {
      id: "dev-1".to_string(),
      display_name: "Pixel 9a".to_string(),
      avd_name: "Pixel_9a".to_string(),
      instance_id: "Pixel_9a#1".to_string(),
      status: DeviceStatus::Running,
      port: 5554,
      ..Device::default()
    }
  }

  // -- naming ---------------------------------------------------------------

  /// "Failed" is not an error message. Every one of these has to name the
  /// device and say what to do next.
  #[test]
  fn asking_about_a_device_with_no_session_names_it_and_says_what_to_do() {
    let (store, _dir) = store_with(vec![running()]);
    let error = session("dev-1", &store).expect_err("no session");
    assert!(error.contains("Pixel 9a"), "{error}");
    assert!(error.contains("Start logcat"), "{error}");
  }

  #[test]
  fn a_display_name_falls_back_to_the_id_when_there_is_none() {
    let (store, _dir) = store_with(vec![
      running(),
      Device {
        id: "dev-blank".to_string(),
        display_name: "   ".to_string(),
        ..Device::default()
      },
    ]);
    assert_eq!(display_name("dev-1", &store), "Pixel 9a");
    assert_eq!(display_name("dev-blank", &store), "dev-blank");
    assert_eq!(display_name("dev-missing", &store), "dev-missing");
  }

  // -- filter resolution ----------------------------------------------------

  /// The letters are logcat's own. A typo must say which ones are valid rather
  /// than silently filtering nothing.
  #[tokio::test]
  async fn a_bad_priority_letter_is_refused_with_the_valid_ones() {
    let error = FilterRequest {
      min_level: Some("Q".to_string()),
      ..FilterRequest::default()
    }
    .resolve(None)
    .await
    .expect_err("bad letter");
    assert!(error.contains("\"Q\""), "{error}");
    assert!(error.contains("V, D, I, W, E, F or S"), "{error}");
  }

  /// The path that must not touch adb: a filter change with no package name.
  /// The `Adb` here points at nothing, so a round trip would fail the test.
  #[tokio::test]
  async fn a_filter_with_no_package_never_reaches_the_device() {
    let request = FilterRequest {
      min_level: Some("w".to_string()),
      tags: vec!["ActivityManager".to_string()],
      pids: vec![3, 1, 2, 1],
      search: Some("boom".to_string()),
      ..FilterRequest::default()
    };
    assert!(!request.needs_device());
    let (filter, packages) = request.resolve(None).await.expect("resolves locally");
    assert_eq!(filter.min_level, Some(LogLevel::Warn));
    assert_eq!(filter.tags, vec!["ActivityManager"]);
    assert_eq!(filter.pids, vec![1, 2, 3], "sorted and deduplicated");
    assert_eq!(filter.search.as_deref(), Some("boom"));
    assert!(filter.include_structural, "the safe default is on");
    assert!(packages.is_empty());
  }

  #[tokio::test]
  async fn a_package_name_is_the_only_thing_that_needs_the_device() {
    let request = FilterRequest {
      packages: vec!["com.example.app".to_string()],
      ..FilterRequest::default()
    };
    assert!(request.needs_device());
    let error = request.resolve(None).await.expect_err("needs a device");
    assert!(error.contains("com.example.app"), "{error}");
  }

  #[tokio::test]
  async fn an_empty_priority_string_is_no_filter_rather_than_an_error() {
    for blank in ["", "  "] {
      let (filter, _) = FilterRequest {
        min_level: Some(blank.to_string()),
        ..FilterRequest::default()
      }
      .resolve(None)
      .await
      .expect("blank is not a filter");
      assert_eq!(filter.min_level, None);
    }
  }

  #[tokio::test]
  async fn structural_records_can_be_turned_off_from_the_frontend() {
    let (filter, _) = FilterRequest {
      include_structural: Some(false),
      ..FilterRequest::default()
    }
    .resolve(None)
    .await
    .expect("resolves");
    assert!(!filter.include_structural);
    let (filter, _) = FilterRequest::default()
      .resolve(None)
      .await
      .expect("resolves");
    assert!(filter.include_structural, "absent means on");
  }

  #[tokio::test]
  async fn a_filter_request_deserialises_from_what_the_frontend_sends() {
    let request: FilterRequest =
      serde_json::from_str(r#"{"min_level":"E","tags":["AndroidRuntime"],"search":"crash"}"#)
        .expect("deserialize");
    let (filter, _) = request.resolve(None).await.expect("resolves");
    assert_eq!(filter.min_level, Some(LogLevel::Error));
    assert_eq!(filter.tags, vec!["AndroidRuntime"]);
    // Every field is `#[serde(default)]`, so a partial object is valid.
    let empty: FilterRequest = serde_json::from_str("{}").expect("deserialize");
    assert!(!empty.needs_device());
  }

  #[test]
  fn a_start_request_deserialises_with_every_field_optional() {
    let request: StartLogcatRequest = serde_json::from_str("{}").expect("deserialize");
    assert!(request.buffers.is_empty());
    assert!(!request.push_filter_to_device, "the safe default is off");
    assert!(!request.from_now);
    assert_eq!(request.buffer_capacity, None);
  }

  // -- idempotent stops -----------------------------------------------------

  #[tokio::test]
  async fn stopping_something_that_is_not_running_is_not_an_error() {
    assert!(
      !stop_logcat("no-such-device".to_string()).await.expect("ok"),
      "the stop button and a device going away race constantly"
    );
    assert!(
      !cancel_bugreport("no-such-device".to_string())
        .await
        .expect("ok")
    );
  }

  #[test]
  fn shutting_down_with_nothing_running_stops_nothing() {
    assert_eq!(shutdown_all(), (0, 0));
  }

  // -- icebox ---------------------------------------------------------------

  /// "We could not ask" and "it is not supported" are different answers and a
  /// user acts on them differently, so a stopped device must not be reported
  /// as unsupported.
  #[tokio::test]
  async fn icebox_support_for_a_device_that_cannot_be_asked_is_unknown() {
    let (store, _dir) = store_with(vec![Device {
      id: "dev-stopped".to_string(),
      display_name: "Stopped".to_string(),
      status: DeviceStatus::Stopped,
      port: 0,
      ..Device::default()
    }]);
    match icebox_support("dev-stopped", &store).await {
      IceboxSupport::Unknown { reason } => assert!(reason.contains("not running"), "{reason}"),
      other => panic!("a stopped device is not evidence of anything: {other:?}"),
    }
    match icebox_support("dev-missing", &store).await {
      IceboxSupport::Unknown { reason } => assert!(reason.contains("dev-missing"), "{reason}"),
      other => panic!("{other:?}"),
    }
  }

  /// A writable device with `icebox` can snapshot on a crash; a read-only
  /// fan-out clone cannot, because `-read-only` makes the console refuse every
  /// snapshot. The answer follows the device record, not a constant.
  #[test]
  fn icebox_follows_whether_the_device_runs_read_only() {
    let verbs: std::collections::BTreeSet<String> =
      ["icebox", "avd"].iter().map(|s| (*s).to_string()).collect();
    let writable = running();
    assert_eq!(icebox_for(&writable, &verbs), IceboxSupport::Available);
    let clone = Device {
      read_only: true,
      ..running()
    };
    assert_eq!(icebox_for(&clone, &verbs), IceboxSupport::ReadOnlyConflict);
    let no_icebox: std::collections::BTreeSet<String> =
      ["avd"].iter().map(|s| (*s).to_string()).collect();
    assert_eq!(
      icebox_for(&writable, &no_icebox),
      IceboxSupport::Unsupported
    );
  }

  // -- serde shapes the frontend depends on ---------------------------------

  #[test]
  fn a_crash_report_serialises_with_the_snapshot_state_alongside_the_crashes() {
    let json = serde_json::to_string(&CrashReport {
      device_id: "dev-1".to_string(),
      crashes: Vec::new(),
      snapshot_on_crash: IceboxSupport::Unsupported,
    })
    .expect("serialize");
    assert!(json.contains("\"snapshot_on_crash\""), "{json}");
    assert!(json.contains("\"state\":\"unsupported\""), "{json}");
  }

  #[test]
  fn the_bugreport_status_names_reach_the_frontend_unchanged() {
    for (status, expected) in [
      (BugreportStatus::Completed, "completed"),
      (BugreportStatus::Failed, "failed"),
      (BugreportStatus::Cancelled, "cancelled"),
    ] {
      let json = serde_json::to_string(&status).expect("serialize");
      assert_eq!(json, format!("\"{expected}\""));
    }
  }

  #[test]
  fn an_export_format_deserialises_from_what_the_frontend_sends() {
    assert_eq!(
      serde_json::from_str::<ExportFormat>("\"text\"").expect("text"),
      ExportFormat::Text
    );
    assert_eq!(
      serde_json::from_str::<ExportFormat>("\"jsonl\"").expect("jsonl"),
      ExportFormat::Jsonl
    );
    assert_eq!(ExportFormat::default(), ExportFormat::Text);
  }
}
