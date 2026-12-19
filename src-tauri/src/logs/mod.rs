//! Logcat, bug reports and crash capture.
//!
//! No competitor surfaces the device log in-app, so this is the developer-facing
//! differentiator. Three features share one module because they share one
//! source: everything here is either reading `logcat` or reading what `logcat`
//! saw.
//!
//! - [`logcat`] — a followed `adb logcat -v threadtime`, parsed into records,
//!   held in a bounded ring, filtered host-side, batched to the UI, exportable.
//! - [`crash`] — a pure state machine over those records that recognises a Java
//!   `FATAL EXCEPTION`, a native tombstone and an ANR, so the UI can flag a
//!   crashed app without the user reading the stream.
//! - [`bugreport`] — `bugreportz -p` with real progress and cancellation, then
//!   a pull of the zip it produced.
//!
//! # This module owns no process handling of its own
//!
//! Every spawn goes through [`crate::adb::stream`], which goes through
//! [`crate::runtime::proc::hidden_command`]. That is what stops Windows opening
//! a console window per stream, and it is what guarantees an `adb logcat`
//! cannot outlive the app: the stream registry kills and reaps on stop, on
//! `stop_all`, and on `Drop`. Nothing here calls `std::process::Command::new`.
//!
//! # What was verified, and on what
//!
//! Every claim in this module tree was checked against **platform-tools
//! 36.0.0-13206524** driving a live **Pixel_9a** AVD
//! (`android-36/google_apis_playstore/arm64-v8a`, build
//! `BE2A.250530.026.D1`) and against emulator console build 36.2.12.0. The
//! captured output is quoted at each place it decides something, and the test
//! fixtures are that output verbatim rather than a remembered format.
//!
//! The three findings that shaped the design:
//!
//! 1. **`--pid` takes exactly one pid.** `logcat --pid=658 --pid=1070` answers
//!    `logcat: Only one --pid argument can be provided.` and `--pid=658,1070`
//!    answers `logcat: pid '658,1070' out of range.` A package with more than
//!    one process therefore *cannot* be filtered device-side, only host-side.
//! 2. **A bad `-e` regex aborts logcat on the device.** `logcat -d -e '['`
//!    exits **134** with `regex_error was thrown in -fno-exceptions mode` and
//!    leaves a real tombstone in the crash buffer. Free-text search is never
//!    pushed to the device for that reason; see [`logcat::LogFilter`].
//! 3. **`--------- beginning of crash` is a buffer divider, not a crash.**
//!    `logcat -b crash` prints it as its first line whether the newest crash is
//!    one second or one hour old. Treating it as a crash marker would raise a
//!    phantom crash every time a stream starts, so [`crash`] does not.

pub mod bugreport;
pub mod crash;
pub mod follow;
pub mod logcat;
pub mod reconnect;

use crate::adb::AdbError;
use std::fmt;
use std::path::PathBuf;

/// Tauri event carrying a batch of new log records. Payload:
/// [`logcat::LogBatch`].
pub const EVENT_LOGCAT_BATCH: &str = "logcat-batch";
/// Tauri event fired once when a logcat stream ends, however it ended. Payload:
/// [`logcat::LogcatClosed`].
pub const EVENT_LOGCAT_CLOSED: &str = "logcat-closed";
/// Tauri event fired when a stream loses its device and when it connects
/// again. Payload: [`logcat::LogcatConnection`].
pub const EVENT_LOGCAT_CONNECTION: &str = "logcat-connection";
/// Tauri event carrying one recognised crash. Payload: [`crash::CrashEvent`].
pub const EVENT_CRASH: &str = "logcat-crash";
/// Tauri event carrying bug report progress. Payload:
/// [`bugreport::BugreportProgress`].
pub const EVENT_BUGREPORT_PROGRESS: &str = "bugreport-progress";
/// Tauri event fired once when a bug report ends. Payload:
/// [`bugreport::BugreportOutcome`].
pub const EVENT_BUGREPORT_FINISHED: &str = "bugreport-finished";

/// Everything this module can fail at, in a form a caller can branch on.
///
/// Each variant carries what was attempted and on which device, because
/// "failed" is not an error message: the user has to know whether to retry,
/// pick a different device, or free up disk.
#[derive(Debug)]
pub enum LogsError {
  /// The `adb` layer refused or could not run. Its message is already specific.
  Adb(AdbError),
  /// A command needs a running logcat and there is none.
  NoSession { device: String },
  /// A second start for a device that is already streaming.
  AlreadyStreaming { device: String },
  /// A second bug report for a device already taking one.
  BugreportInFlight { device: String },
  /// No bug report to cancel.
  NoBugreport { device: String },
  /// Host-side IO: writing an export, creating a directory, reading a pull.
  Io {
    /// What was being attempted, as a verb phrase: `write the logcat export`.
    what: String,
    path: PathBuf,
    detail: String,
  },
  /// An argument was rejected before anything was spawned.
  Rejected(String),
  /// A lock was poisoned by a panic in another thread.
  Poisoned(String),
}

impl fmt::Display for LogsError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Adb(e) => write!(f, "{e}"),
      Self::NoSession { device } => write!(
        f,
        "No logcat is running for {device}. Start logcat before asking for its \
         status, filter or export."
      ),
      Self::AlreadyStreaming { device } => write!(
        f,
        "Logcat is already running for {device}. Stop it first, or change the \
         filter instead of starting a second stream."
      ),
      Self::BugreportInFlight { device } => write!(
        f,
        "A bug report is already being taken for {device}. Wait for it to \
         finish or cancel it first."
      ),
      Self::NoBugreport { device } => {
        write!(f, "No bug report is being taken for {device}.")
      }
      Self::Io { what, path, detail } => {
        write!(f, "Could not {what} at {}: {detail}", path.display())
      }
      Self::Rejected(reason) => write!(f, "{reason}"),
      Self::Poisoned(what) => write!(
        f,
        "The {what} was left in an unknown state by an earlier error. Stop and \
         restart logcat for this device."
      ),
    }
  }
}

impl std::error::Error for LogsError {}

impl From<AdbError> for LogsError {
  fn from(error: AdbError) -> Self {
    Self::Adb(error)
  }
}

/// Commands hand the frontend a string, so this is the one conversion they need.
impl From<LogsError> for String {
  fn from(error: LogsError) -> Self {
    error.to_string()
  }
}

/// Wrap a host IO failure with what was being attempted and where.
pub(crate) fn io_error(what: &str, path: impl Into<PathBuf>, error: &std::io::Error) -> LogsError {
  LogsError::Io {
    what: what.to_string(),
    path: path.into(),
    detail: error.to_string(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// Every error has to name the device and say what to do next. A message
  /// that only says something failed sends the user to the logs we are the
  /// logs for.
  #[test]
  fn every_error_names_the_device_and_the_next_step() {
    let cases: Vec<(LogsError, &[&str])> = vec![
      (
        LogsError::NoSession {
          device: "Pixel 9a".to_string(),
        },
        &["Pixel 9a", "Start logcat"],
      ),
      (
        LogsError::AlreadyStreaming {
          device: "Pixel 9a".to_string(),
        },
        &["Pixel 9a", "Stop it first"],
      ),
      (
        LogsError::BugreportInFlight {
          device: "Pixel 9a".to_string(),
        },
        &["Pixel 9a", "cancel"],
      ),
      (
        LogsError::NoBugreport {
          device: "Pixel 9a".to_string(),
        },
        &["Pixel 9a"],
      ),
    ];
    for (error, needles) in cases {
      let text = error.to_string();
      for needle in needles {
        assert!(text.contains(needle), "{text:?} is missing {needle:?}");
      }
    }
  }

  #[test]
  fn an_io_error_says_what_was_attempted_and_where() {
    let error = io_error(
      "write the logcat export",
      "/tmp/out.log",
      &std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied"),
    );
    let text = error.to_string();
    assert!(text.contains("write the logcat export"), "{text}");
    assert!(text.contains("/tmp/out.log"), "{text}");
    assert!(text.contains("denied"), "{text}");
  }

  #[test]
  fn an_adb_failure_keeps_adbs_own_words() {
    let error: LogsError = AdbError::Failed {
      verb: "logcat".to_string(),
      code: Some(1),
      message: "logcat: Unknown -b buffer 'nosuchbuf'.".to_string(),
    }
    .into();
    let text = error.to_string();
    assert!(text.contains("nosuchbuf"), "{text}");
  }

  #[test]
  fn errors_convert_to_the_string_a_command_returns() {
    let text: String = LogsError::Rejected("no".to_string()).into();
    assert_eq!(text, "no");
  }
}
