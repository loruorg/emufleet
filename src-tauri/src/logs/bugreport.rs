//! `adb bugreport`, with progress that is real and cancellation that is honest.
//!
//! # Why this does not run `adb bugreport`
//!
//! `adb bugreport <path>` is the obvious call and it was measured first. On a
//! **pipe** — which is what every spawn in this app writes to — it prints
//! nothing at all until it is finished. Captured here, streams separated:
//!
//! ```text
//! $ adb -s emulator-5554 bugreport ./probe.zip   # 22.7 s, exit 0
//! stdout: Bug report copied to ./probe.zip
//! stderr: /data/user_de/0/com.android.shell/files/bugreports/bugreport-...zip:
//!         1 file pulled, 0 skipped. 213.9 MB/s (8030895 bytes in 0.036s)
//! ```
//!
//! Two lines, both at the end. It *does* print progress, but only when stdout
//! is a terminal — run under a pty the same command emits, `\r` separated:
//!
//! ```text
//! [ 64%] generating probe2.zip
//! [100%] generating probe2.zip
//! [  0%] pulling probe2.zip
//! ```
//!
//! Getting that would mean allocating a host pty, which needs `unsafe` (this
//! crate is `unsafe_code = "forbid"`) and has no Windows equivalent. So there
//! would be no progress bar for an operation that takes 22 s here and minutes
//! on a real workload.
//!
//! `bugreportz` is the answer, and it is the interface Android provides for
//! exactly this. Verified present at version **1.2** on this image:
//!
//! ```text
//! $ adb shell bugreportz -h
//! usage: bugreportz [-hpsv]
//!   -h: to display this help message
//!   -p: display progress
//!   -s: stream content to standard output
//!   -v: to display the version
//!   or no arguments to generate a zipped bugreport
//! ```
//!
//! and `-p` is pipe-friendly. Captured from a real run, bytes checked with
//! `od -c`: records are separated by a **bare `\n`** — 73 lines, 0 carriage
//! returns — so [`crate::adb::stream::LineAssembler`] splits it correctly with
//! no special handling.
//!
//! ```text
//! PROGRESS:20/1680
//! BEGIN:/data/user_de/0/com.android.shell/files/bugreports/bugreport-...zip
//! PROGRESS:60/1680
//! …
//! OK:/data/user_de/0/com.android.shell/files/bugreports/bugreport-...zip
//! ```
//!
//! # Two traps in that output, both measured
//!
//! **`OK:` is not the last line.** In the captured run it was line **71 of
//! 73**, followed by `PROGRESS:1670/1680` and `PROGRESS:1680/1680`. Anything
//! that reads the tail to find the result concludes the run failed. [`Signals`]
//! scans every line and keeps the first terminal one.
//!
//! **The denominator is an estimate.** `dumpstate` says so itself in logcat:
//! `Final progress: 1680/1680 (estimated 1680)`. A run that needs more steps
//! than estimated goes past its own total, so [`percent_of`] clamps.
//!
//! # Cancellation tells the truth
//!
//! Killing the host side does **not** stop the device. Measured: `adb shell
//! bugreportz -p` was killed 6 s in, and `pidof dumpstate` still returned the
//! same pid 16 s later. `adb shell setprop ctl.stop dumpstate` was then tried
//! and also did not stop it — `setprop` exited 0 and `dumpstate` was still
//! running 10 s afterwards.
//!
//! So there is no shell-level way to abort a `dumpstate` on a production image.
//! Cancelling here stops the wait, stops the pull and best-effort removes the
//! file, and [`BugreportOutcome::device_still_working`] says plainly that the
//! device is still finishing the report. Pretending otherwise would leave a
//! user wondering why their emulator is busy for the next minute.
//!
//! # A foot-gun worth naming
//!
//! `adb bugreport` has **no help flag**. `adb bugreport --help` treats `--help`
//! as the destination path: it took a real 7.9 MB bug report and wrote it to a
//! file called `--help.zip`. Every argument is a path. That is another reason
//! nothing here passes user input to it.

use super::{LogsError, io_error};
use crate::adb::Adb;
use crate::adb::serial::Serial;
use crate::adb::stream::{self, StreamBatch, StreamClosed, StreamSink};
use crate::adb::transfer::{self, PullOptions};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Shortest gap between progress events. `bugreportz` emits about two a second,
/// so this rarely bites; it is here so a chattier `dumpstate` cannot outpace
/// the UI.
pub const PROGRESS_MIN_INTERVAL: Duration = Duration::from_millis(200);

/// How long to wait for the device-side cleanup of a finished report.
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(30);

// ---------------------------------------------------------------------------
// The protocol, parsed
// ---------------------------------------------------------------------------

/// One line of `bugreportz -p` output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BugreportSignal {
  /// `PROGRESS:20/1680`. The total is an estimate and can be exceeded.
  Progress { current: u64, total: u64 },
  /// `BEGIN:<device path>`, printed once the destination is chosen.
  Begin { device_path: String },
  /// `OK:<device path>`. The report is written *on the device*; it still has
  /// to be pulled.
  Finished { device_path: String },
  /// `FAIL:<message>`.
  Failed { message: String },
  /// Anything else. Kept rather than dropped: if `bugreportz` ever grows a
  /// verb, its output ends up in the outcome's detail instead of vanishing.
  Other(String),
}

/// Parse one line of `bugreportz -p`.
///
/// Total: every input produces a signal and nothing panics.
pub fn parse_signal(line: &str) -> BugreportSignal {
  let line = line.trim_end_matches(['\r', '\n']);
  if let Some(rest) = line.strip_prefix("PROGRESS:") {
    if let Some((current, total)) = rest.split_once('/')
      && let (Ok(current), Ok(total)) = (current.trim().parse(), total.trim().parse())
    {
      return BugreportSignal::Progress { current, total };
    }
    return BugreportSignal::Other(line.to_string());
  }
  if let Some(path) = line.strip_prefix("BEGIN:") {
    return BugreportSignal::Begin {
      device_path: path.trim().to_string(),
    };
  }
  if let Some(path) = line.strip_prefix("OK:") {
    return BugreportSignal::Finished {
      device_path: path.trim().to_string(),
    };
  }
  if let Some(message) = line.strip_prefix("FAIL:") {
    return BugreportSignal::Failed {
      message: message.trim().to_string(),
    };
  }
  BugreportSignal::Other(line.to_string())
}

/// Percent complete, clamped.
///
/// `dumpstate`'s total is an estimate — it logs `Final progress: 1680/1680
/// (estimated 1680)` — so a run can genuinely exceed its own denominator. A
/// progress bar that reads 118% is worse than one that sits at 99.
pub fn percent_of(current: u64, total: u64) -> u8 {
  if total == 0 {
    return 0;
  }
  let percent = current.saturating_mul(100) / total;
  percent.min(100) as u8
}

/// What every line of a run added up to.
///
/// Built by scanning, never by reading the tail: `OK:` arrived at line 71 of 73
/// in the captured run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Signals {
  pub device_path: Option<String>,
  pub finished_path: Option<String>,
  pub failure: Option<String>,
  pub last_progress: Option<(u64, u64)>,
  /// Lines that were none of the above, capped so a chatty build cannot grow
  /// this without bound.
  pub other: Vec<String>,
}

/// How many unrecognised lines are kept for the outcome's detail.
const MAX_OTHER_LINES: usize = 32;

impl Signals {
  /// Fold one signal in.
  pub fn absorb(&mut self, signal: BugreportSignal) {
    match signal {
      BugreportSignal::Progress { current, total } => self.last_progress = Some((current, total)),
      BugreportSignal::Begin { device_path } => self.device_path = Some(device_path),
      // First terminal line wins, so a stray later line cannot rewrite the
      // result of a run that already succeeded.
      BugreportSignal::Finished { device_path } => {
        self.device_path = Some(device_path.clone());
        self.finished_path.get_or_insert(device_path);
      }
      BugreportSignal::Failed { message } => {
        self.failure.get_or_insert(message);
      }
      BugreportSignal::Other(text) => {
        if !text.trim().is_empty() && self.other.len() < MAX_OTHER_LINES {
          self.other.push(text);
        }
      }
    }
  }
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

/// Where a run has got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BugreportPhase {
  /// Spawned; `dumpstate` has not reported anything yet.
  Starting,
  /// `dumpstate` is collecting. This is the long part.
  Generating,
  /// The zip exists on the device and is being copied to the host.
  Pulling,
}

/// A progress tick for the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BugreportProgress {
  pub device_id: String,
  pub phase: BugreportPhase,
  /// 0-100, clamped. See [`percent_of`].
  pub percent: u8,
  pub current: u64,
  /// An estimate, not a promise.
  pub total: u64,
  pub elapsed_ms: u64,
}

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BugreportStatus {
  Completed,
  Failed,
  Cancelled,
}

/// The last word on a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BugreportOutcome {
  pub device_id: String,
  pub status: BugreportStatus,
  /// Where the zip landed on this machine. `None` unless it completed.
  pub path: Option<PathBuf>,
  pub bytes: u64,
  /// Where it was written on the device, when that got as far as being chosen.
  pub device_path: Option<String>,
  /// A sentence for the user. Never just "failed".
  pub message: String,
  pub elapsed_ms: u64,
  /// **The honest part of a cancel.** `true` when the host stopped waiting but
  /// `dumpstate` is still running on the device. Measured: killing `adb shell
  /// bugreportz` leaves `dumpstate` alive, and `setprop ctl.stop dumpstate`
  /// does not stop it either.
  pub device_still_working: bool,
}

/// Where bug report events go. Separate from [`LogSink`] so a caller can take a
/// report without a logcat session running.
pub trait BugreportSink: Send + Sync + 'static {
  fn progress(&self, progress: BugreportProgress);
  fn finished(&self, outcome: BugreportOutcome);
}

/// A sink that forwards to the frontend as Tauri events.
pub struct TauriBugreportSink {
  app: tauri::AppHandle,
}

impl TauriBugreportSink {
  pub fn new(app: tauri::AppHandle) -> Self {
    Self { app }
  }
}

impl BugreportSink for TauriBugreportSink {
  fn progress(&self, progress: BugreportProgress) {
    use tauri::Emitter;
    if let Err(e) = self.app.emit(super::EVENT_BUGREPORT_PROGRESS, &progress) {
      log::warn!("could not emit {}: {e}", super::EVENT_BUGREPORT_PROGRESS);
    }
  }

  fn finished(&self, outcome: BugreportOutcome) {
    use tauri::Emitter;
    if let Err(e) = self.app.emit(super::EVENT_BUGREPORT_FINISHED, &outcome) {
      log::warn!("could not emit {}: {e}", super::EVENT_BUGREPORT_FINISHED);
    }
  }
}

// ---------------------------------------------------------------------------
// The job
// ---------------------------------------------------------------------------

/// One in-flight bug report.
pub struct BugreportJob {
  device_id: String,
  stream_id: String,
  destination: PathBuf,
  started: Instant,
  cancelled: Arc<AtomicBool>,
  signals: Mutex<Signals>,
  last_progress_at: Mutex<Instant>,
  last_percent: AtomicU64,
  sink: Arc<dyn BugreportSink>,
}

/// Hand-written for the same reason as [`super::logcat::LogcatSession`]'s: a
/// job owns an `Arc<dyn BugreportSink>`.
impl std::fmt::Debug for BugreportJob {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("BugreportJob")
      .field("device_id", &self.device_id)
      .field("destination", &self.destination)
      .field("cancelled", &self.is_cancelled())
      .finish_non_exhaustive()
  }
}

impl BugreportJob {
  fn elapsed_ms(&self) -> u64 {
    self.started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
  }

  pub fn destination(&self) -> &Path {
    &self.destination
  }

  pub fn is_cancelled(&self) -> bool {
    self.cancelled.load(Ordering::SeqCst)
  }

  /// Fold in a line and emit progress if enough has changed.
  fn absorb(&self, line: &str) {
    let signal = parse_signal(line);
    let progress = match &signal {
      BugreportSignal::Progress { current, total } => Some((*current, *total)),
      _ => None,
    };
    if let Ok(mut signals) = self.signals.lock() {
      signals.absorb(signal);
    }
    let Some((current, total)) = progress else {
      return;
    };
    let percent = percent_of(current, total);
    // Rate limited *and* deduplicated: a run that sits at 64% for ten seconds
    // should not produce fifty identical events.
    let due = {
      let Ok(mut last) = self.last_progress_at.lock() else {
        return;
      };
      let changed =
        self.last_percent.swap(u64::from(percent), Ordering::SeqCst) != u64::from(percent);
      if changed || last.elapsed() >= PROGRESS_MIN_INTERVAL {
        *last = Instant::now();
        true
      } else {
        false
      }
    };
    if due {
      self.sink.progress(BugreportProgress {
        device_id: self.device_id.clone(),
        phase: BugreportPhase::Generating,
        percent,
        current,
        total,
        elapsed_ms: self.elapsed_ms(),
      });
    }
  }
}

/// The stream sink that drives a job.
struct JobSink {
  job: Arc<BugreportJob>,
  adb: Adb,
  serial: Serial,
}

impl StreamSink for JobSink {
  fn batch(&self, batch: StreamBatch) {
    for line in &batch.lines {
      self.job.absorb(&line.text);
    }
  }

  fn closed(&self, closed: StreamClosed) {
    // The pull is async and this runs on the stream's reader thread, so the
    // rest of the job moves onto the runtime.
    let job = Arc::clone(&self.job);
    let adb = self.adb.clone();
    let serial = self.serial.clone();
    tauri::async_runtime::spawn(async move {
      finish_job(job, adb, serial, closed).await;
    });
  }
}

/// Everything after `bugreportz` exits: pull, tidy up, report.
async fn finish_job(job: Arc<BugreportJob>, adb: Adb, serial: Serial, closed: StreamClosed) {
  let signals = job
    .signals
    .lock()
    .map(|signals| signals.clone())
    .unwrap_or_default();
  let cancelled = job.is_cancelled();

  let outcome = if cancelled {
    // Best effort only, and it will usually fail while `dumpstate` still holds
    // the file. Leaving it is the alternative, and this device may take
    // hundreds of these over its life.
    if let Some(path) = signals.device_path.as_deref() {
      remove_device_file(&adb, &serial, path).await;
    }
    BugreportOutcome {
      device_id: job.device_id.clone(),
      status: BugreportStatus::Cancelled,
      path: None,
      bytes: 0,
      device_path: signals.device_path.clone(),
      message: "Bug report cancelled.".to_string(),
      elapsed_ms: job.elapsed_ms(),
      // The measured truth: the host stopped waiting, the device did not stop
      // working.
      device_still_working: true,
    }
  } else if let Some(message) = signals.failure.clone() {
    BugreportOutcome {
      device_id: job.device_id.clone(),
      status: BugreportStatus::Failed,
      path: None,
      bytes: 0,
      device_path: signals.device_path.clone(),
      message: format!("The device could not produce a bug report: {message}"),
      elapsed_ms: job.elapsed_ms(),
      device_still_working: false,
    }
  } else if let Some(device_path) = signals.finished_path.clone() {
    // Not a reason to skip the cleanup: the user cancelled while the device
    // was writing its last bytes, and the report is not wanted.
    job.sink.progress(BugreportProgress {
      device_id: job.device_id.clone(),
      phase: BugreportPhase::Pulling,
      percent: 100,
      current: signals.last_progress.map_or(0, |(current, _)| current),
      total: signals.last_progress.map_or(0, |(_, total)| total),
      elapsed_ms: job.elapsed_ms(),
    });
    pull_outcome(&job, &adb, &serial, &device_path).await
  } else {
    // No OK, no FAIL. Either the transport went away or `bugreportz` died.
    let detail = if !closed.stderr.is_empty() {
      closed.stderr.clone()
    } else if !signals.other.is_empty() {
      signals.other.join("; ")
    } else {
      format!(
        "bugreportz exited {} without saying where the report went",
        closed
          .exit_code
          .map_or_else(|| "on a signal".to_string(), |code| code.to_string())
      )
    };
    BugreportOutcome {
      device_id: job.device_id.clone(),
      status: BugreportStatus::Failed,
      path: None,
      bytes: 0,
      device_path: signals.device_path.clone(),
      message: format!("The bug report did not finish: {detail}"),
      elapsed_ms: job.elapsed_ms(),
      device_still_working: false,
    }
  };

  registry().forget(&job.device_id);
  job.sink.finished(outcome);
}

/// The cancelled outcome. The host stopped; the device may still work.
fn cancelled_outcome(job: &BugreportJob, device_path: Option<String>) -> BugreportOutcome {
  BugreportOutcome {
    device_id: job.device_id.clone(),
    status: BugreportStatus::Cancelled,
    path: None,
    bytes: 0,
    device_path,
    message: "Bug report cancelled.".to_string(),
    elapsed_ms: job.elapsed_ms(),
    device_still_working: false,
  }
}

/// The id of the copy of a finished report, so [`cancel`] can stop it.
fn pull_id(device_id: &str) -> String {
  format!("bugreport-pull:{device_id}")
}

/// Pull the finished zip and tidy the device.
///
/// A cancel during the copy stops it, removes the part on the host, and
/// reports the cancel. Before, the copy went on and the run said "saved".
async fn pull_outcome(
  job: &BugreportJob,
  adb: &Adb,
  serial: &Serial,
  device_path: &str,
) -> BugreportOutcome {
  if job.is_cancelled() {
    remove_device_file(adb, serial, device_path).await;
    return cancelled_outcome(job, Some(device_path.to_string()));
  }
  let pulled = transfer::pull_as(
    adb,
    serial,
    device_path,
    &job.destination,
    PullOptions::default(),
    &pull_id(&job.device_id),
  )
  .await;
  if job.is_cancelled() {
    let _ = std::fs::remove_file(&job.destination);
    remove_device_file(adb, serial, device_path).await;
    return cancelled_outcome(job, Some(device_path.to_string()));
  }
  match pulled {
    Ok(_) => {
      let bytes = std::fs::metadata(&job.destination)
        .map(|meta| meta.len())
        .unwrap_or(0);
      // The device keeps every report it has ever taken in
      // `/data/user_de/0/com.android.shell/files/bugreports/`; this one was
      // 8 MB. Left alone, a device used for a week fills up.
      remove_device_file(adb, serial, device_path).await;
      BugreportOutcome {
        device_id: job.device_id.clone(),
        status: BugreportStatus::Completed,
        path: Some(job.destination.clone()),
        bytes,
        device_path: Some(device_path.to_string()),
        message: format!("Bug report saved to {}", job.destination.display()),
        elapsed_ms: job.elapsed_ms(),
        device_still_working: false,
      }
    }
    Err(error) => BugreportOutcome {
      device_id: job.device_id.clone(),
      status: BugreportStatus::Failed,
      path: None,
      bytes: 0,
      device_path: Some(device_path.to_string()),
      message: format!(
        "The device finished the bug report at {device_path} but it could not be copied to {}: \
         {error}",
        job.destination.display()
      ),
      elapsed_ms: job.elapsed_ms(),
      device_still_working: false,
    },
  }
}

/// Best-effort `rm` of a device-side report. Never fails the run: the report is
/// already on the host by this point, and a device that refuses the delete is
/// not a reason to tell the user their bug report failed.
async fn remove_device_file(adb: &Adb, serial: &Serial, path: &str) {
  let args = vec!["rm".to_string(), "-f".to_string(), path.to_string()];
  match crate::adb::shell::run(
    adb,
    serial,
    &args,
    crate::adb::shell::Quoting::Quoted,
    CLEANUP_TIMEOUT,
  )
  .await
  {
    Ok(captured) if !captured.success() => {
      log::warn!(
        "could not remove {path} from the device: {}",
        captured.combined_text()
      );
    }
    Err(error) => log::warn!("could not remove {path} from the device: {error}"),
    _ => {}
  }
}

// ---------------------------------------------------------------------------
// The registry
// ---------------------------------------------------------------------------

/// Every bug report in flight, keyed by device id.
#[derive(Default)]
pub struct JobRegistry {
  jobs: Mutex<HashMap<String, Arc<BugreportJob>>>,
}

impl JobRegistry {
  pub fn new() -> Self {
    Self::default()
  }

  pub fn get(&self, device_id: &str) -> Option<Arc<BugreportJob>> {
    self.jobs.lock().ok()?.get(device_id).cloned()
  }

  pub fn is_running(&self, device_id: &str) -> bool {
    self
      .jobs
      .lock()
      .map(|jobs| jobs.contains_key(device_id))
      .unwrap_or(false)
  }

  pub fn ids(&self) -> Vec<String> {
    self
      .jobs
      .lock()
      .map(|jobs| jobs.keys().cloned().collect())
      .unwrap_or_default()
  }

  fn insert(&self, job: Arc<BugreportJob>) -> Result<(), LogsError> {
    let mut jobs = self
      .jobs
      .lock()
      .map_err(|_| LogsError::Poisoned("bug report registry".to_string()))?;
    if jobs.contains_key(&job.device_id) {
      return Err(LogsError::BugreportInFlight {
        device: job.device_id.clone(),
      });
    }
    jobs.insert(job.device_id.clone(), job);
    Ok(())
  }

  fn forget(&self, device_id: &str) -> Option<Arc<BugreportJob>> {
    self.jobs.lock().ok()?.remove(device_id)
  }
}

/// The process-wide job registry. A singleton for the same reason
/// [`super::logcat::registry`] is one.
pub fn registry() -> &'static JobRegistry {
  static REGISTRY: OnceLock<JobRegistry> = OnceLock::new();
  REGISTRY.get_or_init(JobRegistry::new)
}

// ---------------------------------------------------------------------------
// Start and cancel
// ---------------------------------------------------------------------------

/// The `adb` argv for a bug report with progress.
///
/// `shell` rather than `exec-out`, deliberately. This is text, and `shell`
/// keeps stdout and stderr apart and propagates the remote exit code —
/// `exec-out` merges the streams and loses the status. No pty is allocated
/// because the spawn writes to a pipe, so the `\n` separators arrive
/// unmangled; that was checked with `od -c` on a real run (73 lines, 0 CRs).
pub fn bugreportz_args() -> Vec<String> {
  vec![
    "shell".to_string(),
    "bugreportz".to_string(),
    "-p".to_string(),
  ]
}

/// Refuse a destination that cannot work before spawning a 40 second job.
pub fn validate_destination(path: &Path) -> Result<(), LogsError> {
  if path.as_os_str().is_empty() {
    return Err(LogsError::Rejected(
      "Choose a file to save the bug report to.".to_string(),
    ));
  }
  if path.is_dir() {
    return Err(LogsError::Rejected(format!(
      "{} is a folder. Give the bug report a file name ending in .zip.",
      path.display()
    )));
  }
  Ok(())
}

/// Start taking a bug report.
///
/// Returns as soon as the device has been asked; progress and the result
/// arrive on the sink. Nothing here blocks for the minutes a report can take.
pub fn start(
  adb: &Adb,
  serial: &Serial,
  device_id: &str,
  destination: &Path,
  sink: Arc<dyn BugreportSink>,
) -> Result<Arc<BugreportJob>, LogsError> {
  if device_id.trim().is_empty() {
    return Err(LogsError::Rejected(
      "A device id is needed to take a bug report.".to_string(),
    ));
  }
  validate_destination(destination)?;
  if let Some(parent) = destination.parent().filter(|p| !p.as_os_str().is_empty()) {
    std::fs::create_dir_all(parent)
      .map_err(|e| io_error("create the folder for the bug report", parent, &e))?;
  }

  let stream_id = format!("bugreport:{device_id}");
  let job = Arc::new(BugreportJob {
    device_id: device_id.to_string(),
    stream_id: stream_id.clone(),
    destination: destination.to_path_buf(),
    started: Instant::now(),
    cancelled: Arc::new(AtomicBool::new(false)),
    signals: Mutex::new(Signals::default()),
    last_progress_at: Mutex::new(Instant::now()),
    last_percent: AtomicU64::new(u64::MAX),
    sink: Arc::clone(&sink),
  });
  registry().insert(Arc::clone(&job))?;

  let args = bugreportz_args();
  let stream_sink = Arc::new(JobSink {
    job: Arc::clone(&job),
    adb: adb.clone(),
    serial: serial.clone(),
  });
  if let Err(error) = stream::start(
    adb,
    stream::registry(),
    serial,
    stream::StreamRequest {
      id: &stream_id,
      label: "bugreport",
      args: &args,
      // Zero flush interval, for the reason spelled out on
      // `super::logcat::stream_options`: `pump` only checks its interval after
      // a blocking read, so a trickle of progress lines can sit unflushed. It
      // matters less here than for logcat, because `bugreportz` exits and the
      // final flush catches the tail — but a progress bar that lags a line
      // behind for thirty seconds is still wrong.
      options: super::logcat::stream_options(),
    },
    stream_sink,
  ) {
    registry().forget(device_id);
    return Err(error.into());
  }

  sink.progress(BugreportProgress {
    device_id: device_id.to_string(),
    phase: BugreportPhase::Starting,
    percent: 0,
    current: 0,
    total: 0,
    elapsed_ms: 0,
  });
  Ok(job)
}

/// Cancel a bug report.
///
/// `false` when there was nothing running. The host side stops immediately;
/// see [`BugreportOutcome::device_still_working`] for what the device does.
pub fn cancel(device_id: &str) -> bool {
  let Some(job) = registry().get(device_id) else {
    return false;
  };
  job.cancelled.store(true, Ordering::SeqCst);
  // Killing the child closes the pipe, which runs the reader's `closed`, which
  // is what produces the cancelled outcome and forgets the job. When the
  // device has finished and the zip is being copied, the copy is stopped.
  stream::registry().stop(&job.stream_id);
  transfer::stop(&pull_id(device_id));
  true
}

/// Cancel every in-flight report. For app exit and for a device going away.
pub fn cancel_all() -> usize {
  registry().ids().iter().filter(|id| cancel(id)).count()
}

/// Suggest a file name, matching the shape `dumpstate` uses on the device.
///
/// The device's own name is
/// `bugreport-sdk_gphone64_arm64-BE2A.250530.026.D1-2026-08-29-05-31-02.zip`;
/// this keeps the prefix and the timestamp and substitutes the device the user
/// actually named, because "sdk_gphone64_arm64" is the same on every emulator
/// in a fleet.
pub fn suggested_filename(device_name: &str, now: &str) -> String {
  let safe: String = device_name
    .chars()
    .map(|c| {
      if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
        c
      } else {
        '-'
      }
    })
    .collect();
  let safe = safe.trim_matches('-');
  let stamp: String = now
    .chars()
    .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
    .collect();
  let stamp = stamp.trim_matches('-');
  if safe.is_empty() {
    format!("bugreport-{stamp}.zip")
  } else {
    format!("bugreport-{safe}-{stamp}.zip")
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// The captured run, trimmed to its shape. Note where `OK:` sits: **not
  /// last**. In the real 73-line capture it was line 71, with two `PROGRESS:`
  /// lines after it.
  const REAL_RUN: &str = "\
PROGRESS:20/1680
BEGIN:/data/user_de/0/com.android.shell/files/bugreports/bugreport-sdk_gphone64_arm64-BE2A.250530.026.D1-2026-08-29-05-35-13.zip
PROGRESS:60/1680
PROGRESS:110/1680
PROGRESS:1650/1680
OK:/data/user_de/0/com.android.shell/files/bugreports/bugreport-sdk_gphone64_arm64-BE2A.250530.026.D1-2026-08-29-05-35-13.zip
PROGRESS:1670/1680
PROGRESS:1680/1680";

  const DEVICE_PATH: &str = "/data/user_de/0/com.android.shell/files/bugreports/bugreport-sdk_gphone64_arm64-BE2A.250530.026.D1-2026-08-29-05-35-13.zip";

  /// Fold a whole block of captured output into [`Signals`].
  fn parse_all(text: &str) -> Signals {
    let mut signals = Signals::default();
    for line in text.lines() {
      signals.absorb(parse_signal(line));
    }
    signals
  }

  // -- the line parser ------------------------------------------------------

  #[test]
  fn each_signal_shape_parses() {
    assert_eq!(
      parse_signal("PROGRESS:20/1680"),
      BugreportSignal::Progress {
        current: 20,
        total: 1680
      }
    );
    assert_eq!(
      parse_signal(&format!("BEGIN:{DEVICE_PATH}")),
      BugreportSignal::Begin {
        device_path: DEVICE_PATH.to_string()
      }
    );
    assert_eq!(
      parse_signal(&format!("OK:{DEVICE_PATH}")),
      BugreportSignal::Finished {
        device_path: DEVICE_PATH.to_string()
      }
    );
    assert_eq!(
      parse_signal("FAIL:Could not create zip file"),
      BugreportSignal::Failed {
        message: "Could not create zip file".to_string()
      }
    );
  }

  #[test]
  fn the_signal_parser_is_total_and_never_panics() {
    for junk in [
      "",
      " ",
      "PROGRESS:",
      "PROGRESS:abc",
      "PROGRESS:1",
      "PROGRESS:1/",
      "PROGRESS:/2",
      "PROGRESS:1/2/3",
      "OK",
      "random chatter",
      "\u{0}\u{feff}",
    ] {
      match parse_signal(junk) {
        BugreportSignal::Other(kept) => assert_eq!(kept, junk.trim_end_matches(['\r', '\n'])),
        other => assert!(
          matches!(other, BugreportSignal::Progress { .. }),
          "{junk:?} became {other:?}"
        ),
      }
    }
  }

  #[test]
  fn a_trailing_carriage_return_is_not_part_of_a_path() {
    assert_eq!(
      parse_signal("OK:/data/x.zip\r"),
      BugreportSignal::Finished {
        device_path: "/data/x.zip".to_string()
      }
    );
  }

  // -- the scan -------------------------------------------------------------

  /// The trap. `OK:` is not the last line, so anything that reads the tail
  /// concludes the run failed. This is the exact ordering captured on this
  /// machine.
  #[test]
  fn the_result_is_found_even_though_ok_is_not_the_last_line() {
    let signals = parse_all(REAL_RUN);
    assert_eq!(
      signals.finished_path.as_deref(),
      Some(DEVICE_PATH),
      "OK: at line 6 of 8 must still be found"
    );
    assert_eq!(signals.failure, None);
    assert_eq!(
      signals.last_progress,
      Some((1680, 1680)),
      "and the progress after it is still counted"
    );
    assert_ne!(
      REAL_RUN.lines().last(),
      Some(&format!("OK:{DEVICE_PATH}")[..]),
      "the fixture must keep proving OK is not last"
    );
  }

  #[test]
  fn begin_records_the_device_path_before_the_run_finishes() {
    let partial = REAL_RUN.lines().take(3).collect::<Vec<_>>().join("\n");
    let signals = parse_all(&partial);
    assert_eq!(signals.device_path.as_deref(), Some(DEVICE_PATH));
    assert_eq!(
      signals.finished_path, None,
      "a cancelled run knows where to tidy up but not that it succeeded"
    );
  }

  #[test]
  fn a_failure_is_kept_and_the_first_one_wins() {
    let signals = parse_all("PROGRESS:1/10\nFAIL:no space left\nFAIL:something else");
    assert_eq!(signals.failure.as_deref(), Some("no space left"));
    assert_eq!(signals.finished_path, None);
  }

  #[test]
  fn unrecognised_lines_are_kept_but_bounded() {
    let mut text = String::new();
    for i in 0..500 {
      text.push_str(&format!("some unexpected chatter {i}\n"));
    }
    let signals = parse_all(&text);
    assert_eq!(signals.other.len(), MAX_OTHER_LINES);
    assert!(signals.other[0].contains("chatter 0"));
  }

  #[test]
  fn blank_lines_are_not_kept_as_chatter() {
    let signals = parse_all("\n\n   \n");
    assert!(signals.other.is_empty());
  }

  // -- percent --------------------------------------------------------------

  #[test]
  fn percent_is_the_obvious_ratio() {
    assert_eq!(percent_of(0, 1680), 0);
    assert_eq!(percent_of(840, 1680), 50);
    assert_eq!(percent_of(1680, 1680), 100);
  }

  /// `dumpstate` logs `Final progress: 1680/1680 (estimated 1680)`. The total
  /// is an estimate, so a run can exceed it, and a bar reading 118% is worse
  /// than one sitting at 100.
  #[test]
  fn percent_clamps_because_the_total_is_only_an_estimate() {
    assert_eq!(percent_of(2000, 1680), 100);
    assert_eq!(percent_of(u64::MAX, 1), 100, "and cannot overflow");
  }

  #[test]
  fn a_zero_total_is_zero_percent_not_a_division_by_nothing() {
    assert_eq!(percent_of(0, 0), 0);
    assert_eq!(percent_of(5, 0), 0);
  }

  // -- argv and destinations ------------------------------------------------

  /// `shell`, not `exec-out`: `exec-out` merges stderr into the payload and
  /// throws the exit code away.
  #[test]
  fn the_argv_asks_for_progress_over_a_plain_shell() {
    assert_eq!(bugreportz_args(), vec!["shell", "bugreportz", "-p"]);
    assert!(
      !bugreportz_args().contains(&"exec-out".to_string()),
      "exec-out would lose the exit code and merge stderr into the output"
    );
    // And it must survive the stream layer's own argv check.
    assert!(crate::adb::stream::check_stream_args(&bugreportz_args()).is_ok());
  }

  #[test]
  fn a_destination_that_cannot_work_is_refused_before_a_forty_second_job() {
    let error = validate_destination(Path::new("")).expect_err("empty");
    assert!(error.to_string().contains("Choose a file"), "{error}");
    let dir = std::env::temp_dir();
    let error = validate_destination(&dir).expect_err("a folder");
    assert!(error.to_string().contains(".zip"), "{error}");
    assert!(validate_destination(Path::new("/tmp/report.zip")).is_ok());
  }

  #[test]
  fn a_suggested_name_is_safe_for_a_filesystem() {
    assert_eq!(
      suggested_filename("Pixel 9a", "2026-08-29T05:31:02Z"),
      "bugreport-Pixel-9a-2026-08-29T05-31-02Z.zip"
    );
    assert_eq!(
      suggested_filename("../../etc/passwd", "2026"),
      "bugreport-etc-passwd-2026.zip",
      "no separator survives into the name, and the leading run is trimmed"
    );
    assert!(!suggested_filename("a/b", "1").contains('/'));
    assert!(!suggested_filename("", "2026").is_empty());
    assert!(suggested_filename("", "2026").starts_with("bugreport-"));
    assert!(suggested_filename("///", "2026").ends_with(".zip"));
  }

  // -- the job --------------------------------------------------------------

  #[derive(Default)]
  struct Recorder {
    progress: Mutex<Vec<BugreportProgress>>,
    outcome: Mutex<Option<BugreportOutcome>>,
  }

  impl BugreportSink for Recorder {
    fn progress(&self, progress: BugreportProgress) {
      self.progress.lock().expect("lock").push(progress);
    }

    fn finished(&self, outcome: BugreportOutcome) {
      *self.outcome.lock().expect("lock") = Some(outcome);
    }
  }

  fn job(sink: Arc<Recorder>) -> Arc<BugreportJob> {
    Arc::new(BugreportJob {
      device_id: "dev-1".to_string(),
      stream_id: "bugreport:dev-1".to_string(),
      destination: PathBuf::from("/tmp/report.zip"),
      started: Instant::now(),
      cancelled: Arc::new(AtomicBool::new(false)),
      signals: Mutex::new(Signals::default()),
      last_progress_at: Mutex::new(Instant::now() - Duration::from_secs(10)),
      last_percent: AtomicU64::new(u64::MAX),
      sink,
    })
  }

  #[test]
  fn a_job_turns_progress_lines_into_events_and_remembers_the_result() {
    let sink = Arc::new(Recorder::default());
    let job = job(Arc::clone(&sink));
    for line in REAL_RUN.lines() {
      job.absorb(line);
    }
    let signals = job.signals.lock().expect("lock").clone();
    assert_eq!(signals.finished_path.as_deref(), Some(DEVICE_PATH));

    let events = sink.progress.lock().expect("lock");
    assert!(!events.is_empty());
    assert!(
      events.iter().all(|e| e.percent <= 100),
      "no event may exceed 100%"
    );
    assert!(
      events.iter().all(|e| e.phase == BugreportPhase::Generating),
      "every line-driven event is from the generating phase"
    );
    assert_eq!(events.last().map(|e| e.percent), Some(100));
    assert_eq!(events.last().map(|e| e.device_id.as_str()), Some("dev-1"));
  }

  /// A run that sits at one percentage for a while must not produce an event
  /// per line.
  #[test]
  fn identical_progress_is_not_re_emitted_on_every_line() {
    let sink = Arc::new(Recorder::default());
    let job = job(Arc::clone(&sink));
    // Fresh clock, so only the dedup can let anything through.
    *job.last_progress_at.lock().expect("lock") = Instant::now();
    for _ in 0..200 {
      job.absorb("PROGRESS:840/1680");
    }
    let events = sink.progress.lock().expect("lock");
    assert_eq!(
      events.len(),
      1,
      "200 identical lines must not become 200 events"
    );
  }

  #[test]
  fn a_percentage_change_is_always_emitted() {
    let sink = Arc::new(Recorder::default());
    let job = job(Arc::clone(&sink));
    *job.last_progress_at.lock().expect("lock") = Instant::now();
    job.absorb("PROGRESS:0/100");
    job.absorb("PROGRESS:50/100");
    job.absorb("PROGRESS:100/100");
    let events = sink.progress.lock().expect("lock");
    assert_eq!(
      events.iter().map(|e| e.percent).collect::<Vec<_>>(),
      vec![0, 50, 100]
    );
  }

  #[test]
  fn a_non_progress_line_emits_nothing_but_is_still_recorded() {
    let sink = Arc::new(Recorder::default());
    let job = job(Arc::clone(&sink));
    job.absorb(&format!("BEGIN:{DEVICE_PATH}"));
    assert!(sink.progress.lock().expect("lock").is_empty());
    assert_eq!(
      job.signals.lock().expect("lock").device_path.as_deref(),
      Some(DEVICE_PATH)
    );
  }

  // -- the registry ---------------------------------------------------------

  #[test]
  fn an_empty_registry_knows_nothing_and_cancels_nothing() {
    let registry = JobRegistry::new();
    assert!(registry.ids().is_empty());
    assert!(!registry.is_running("dev-1"));
    assert!(registry.get("dev-1").is_none());
    assert!(registry.forget("dev-1").is_none());
  }

  #[test]
  fn one_device_cannot_take_two_reports_at_once() {
    let registry = JobRegistry::new();
    let sink = Arc::new(Recorder::default());
    registry.insert(job(Arc::clone(&sink))).expect("first");
    let error = registry.insert(job(sink)).expect_err("second");
    assert!(error.to_string().contains("already being taken"), "{error}");
    assert!(registry.is_running("dev-1"));
  }

  /// A cancel that lands while the zip is copied must end as cancelled, with
  /// no file left on the host, not as "saved".
  #[tokio::test]
  async fn a_cancel_before_the_copy_reports_cancelled_and_leaves_no_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sink = Arc::new(Recorder::default());
    let job = Arc::new(BugreportJob {
      destination: dir.path().join("report.zip"),
      ..Arc::try_unwrap(job(sink)).expect("one owner")
    });
    job.cancelled.store(true, Ordering::SeqCst);
    let adb = Adb::at(dir.path().join("no-adb"));
    let outcome = pull_outcome(&job, &adb, &Serial::for_console_port(5554), DEVICE_PATH).await;
    assert_eq!(outcome.status, BugreportStatus::Cancelled);
    assert!(outcome.path.is_none());
    assert!(!job.destination.exists());
  }

  #[test]
  fn cancelling_nothing_is_not_an_error() {
    assert!(!cancel("a-device-that-is-not-taking-a-report"));
  }

  #[test]
  fn a_bug_report_needs_a_device_id() {
    struct Discard;
    impl BugreportSink for Discard {
      fn progress(&self, _: BugreportProgress) {}
      fn finished(&self, _: BugreportOutcome) {}
    }
    let adb = Adb::at(PathBuf::from("adb"));
    let error = start(
      &adb,
      &Serial::for_console_port(5554),
      "   ",
      Path::new("/tmp/x.zip"),
      Arc::new(Discard),
    )
    .expect_err("blank id");
    assert!(error.to_string().contains("device id"), "{error}");
  }

  #[test]
  fn an_outcome_serialises_with_the_state_the_frontend_branches_on() {
    let json = serde_json::to_string(&BugreportOutcome {
      device_id: "dev-1".to_string(),
      status: BugreportStatus::Cancelled,
      path: None,
      bytes: 0,
      device_path: Some(DEVICE_PATH.to_string()),
      message: "Bug report cancelled.".to_string(),
      elapsed_ms: 6000,
      device_still_working: true,
    })
    .expect("serialize");
    assert!(json.contains("\"status\":\"cancelled\""), "{json}");
    assert!(
      json.contains("\"device_still_working\":true"),
      "the honest part of a cancel has to reach the UI: {json}"
    );
  }
}
