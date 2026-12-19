//! `adb push` and `adb pull`.
//!
//! Both go over adb's own sync protocol, not through a shell, so a path is
//! delivered byte for byte and no quoting is involved. Two things still need
//! care.
//!
//! **The summary line is not the verdict.** Captured on this machine, a push
//! that failed still printed its summary first:
//!
//! ```text
//! $ adb -s emulator-5554 push /tmp/t.txt /system/nope/t.txt   # exit 1
//! stderr: /tmp/t.txt: 1 file pushed, 0 skipped. 0.2 MB/s (15 bytes in 0.000s)
//!         adb: error: failed to copy '/tmp/t.txt' to '/system/nope/t.txt':
//!              remote secure_mkdirs() failed: Read-only file system
//! ```
//!
//! A caller that reads "1 file pushed" and stops has just reported a write to a
//! read-only partition as a success. The exit code is the authority here; the
//! summary is decoration.
//!
//! **The summary is on stderr.** Even a completely clean push writes nothing at
//! all to stdout, so anything reading only stdout sees an empty result and
//! concludes nothing happened.

//!
//! **A transfer has no fixed deadline.** A 600 s ceiling stopped a large file
//! half way with "timed out". The deadline now follows the size
//! ([`deadline_for`]), and a transfer started with an id ([`push_as`],
//! [`pull_as`]) can be stopped with [`stop`].

use super::parse::{self, TransferSummary};
use super::stream::{self, StreamBatch, StreamClosed, StreamSink};
use super::{Adb, AdbError, Captured, TRANSFER_TIMEOUT};
use crate::adb::serial::Serial;
use crate::runtime::proc::RunError;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The slowest rate a transfer is given time for: 1 MiB/s.
const MIN_RATE_BYTES_PER_SEC: u64 = 1024 * 1024;
/// The deadline when the size is not known.
const UNKNOWN_SIZE_DEADLINE: Duration = Duration::from_secs(3600);

/// How long a transfer of `bytes` may take before it is stopped. Pure.
///
/// Never less than [`TRANSFER_TIMEOUT`], and one second per MiB above that: a
/// 10 GiB file gets close to three hours.
pub fn deadline_for(bytes: Option<u64>) -> Duration {
  match bytes {
    Some(bytes) => TRANSFER_TIMEOUT.max(Duration::from_secs(60 + bytes / MIN_RATE_BYTES_PER_SEC)),
    None => UNKNOWN_SIZE_DEADLINE,
  }
}

/// The total size of a host file or folder. `None` when it cannot be read.
pub fn host_size(path: &Path) -> Option<u64> {
  fn walk(path: &Path, depth: usize) -> Option<u64> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.is_file() {
      return Some(meta.len());
    }
    if !meta.is_dir() || depth > 64 {
      return Some(0);
    }
    let mut total = 0u64;
    for entry in std::fs::read_dir(path).ok()?.flatten() {
      total = total.saturating_add(walk(&entry.path(), depth + 1).unwrap_or(0));
    }
    Some(total)
  }
  walk(path, 0)
}

/// What a device path is, from `stat -c '%F %s'`. Pure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteKind {
  File { bytes: u64 },
  Folder,
  Missing,
}

/// Parse `stat -c '%F %s' PATH`: `regular file 15`, `directory 3452`, or
/// nothing and a non-zero exit for a path that is not there.
pub fn parse_remote_kind(text: &str, exit_ok: bool) -> RemoteKind {
  let line = text.lines().next().unwrap_or("").trim();
  if !exit_ok || line.is_empty() {
    return RemoteKind::Missing;
  }
  if line.starts_with("directory") {
    return RemoteKind::Folder;
  }
  let bytes = line
    .rsplit(' ')
    .next()
    .and_then(|size| size.parse().ok())
    .unwrap_or(0);
  RemoteKind::File { bytes }
}

/// Ask the device what a path is.
pub async fn remote_kind(adb: &Adb, serial: &Serial, path: &str) -> Result<RemoteKind, AdbError> {
  validate_remote_path(path)?;
  let args = vec![
    "stat".to_string(),
    "-L".to_string(),
    "-c".to_string(),
    "%F %s".to_string(),
    path.to_string(),
  ];
  let captured = super::shell::run(
    adb,
    serial,
    &args,
    super::shell::Quoting::Quoted,
    super::QUICK_TIMEOUT,
  )
  .await?;
  Ok(parse_remote_kind(
    &captured.stdout_text(),
    captured.success(),
  ))
}

/// The size of a device file or folder, for a deadline. `None` when unknown.
async fn remote_size(adb: &Adb, serial: &Serial, path: &str) -> Option<u64> {
  match remote_kind(adb, serial, path).await.ok()? {
    RemoteKind::File { bytes } => Some(bytes),
    RemoteKind::Missing => None,
    RemoteKind::Folder => {
      let args = vec!["du".to_string(), "-sk".to_string(), path.to_string()];
      let captured = super::shell::run(
        adb,
        serial,
        &args,
        super::shell::Quoting::Quoted,
        super::SHELL_TIMEOUT,
      )
      .await
      .ok()?;
      captured
        .stdout_text()
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()
        .map(|kib| kib * 1024)
    }
  }
}

/// Stop a transfer started with an id. False when none was running.
pub fn stop(id: &str) -> bool {
  stream::registry().stop(id)
}

/// What a finished transfer did.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct TransferOutcome {
  pub files: u32,
  pub skipped: u32,
  pub bytes: Option<u64>,
  pub elapsed: Option<String>,
  /// Everything adb printed, both streams. Kept because a partially-successful
  /// directory push says which entries it could not write and that is worth
  /// showing rather than reducing to a count.
  pub detail: String,
}

impl TransferOutcome {
  fn from(summary: Option<TransferSummary>, detail: String) -> Self {
    let summary = summary.unwrap_or_default();
    Self {
      files: summary.files,
      skipped: summary.skipped,
      bytes: summary.bytes,
      elapsed: summary.elapsed,
      detail,
    }
  }
}

/// Reject a device-side path that is not one.
///
/// The path reaches adb's sync service directly, so there is no shell to
/// protect against. What this refuses is a path adb's *option parser* would
/// eat (a leading `-`), an empty one, and one carrying a newline — which would
/// split the summary line this module then parses.
pub fn validate_remote_path(path: &str) -> Result<(), AdbError> {
  if path.trim().is_empty() {
    return Err(AdbError::Rejected(
      "No path on the device was given.".to_string(),
    ));
  }
  if path.starts_with('-') {
    return Err(AdbError::Rejected(format!(
      "{path:?} starts with '-', which adb would read as an option."
    )));
  }
  if let Some(bad) = path
    .chars()
    .find(|c| *c == '\n' || *c == '\r' || c.is_control())
  {
    return Err(AdbError::Rejected(format!(
      "{path:?} contains {bad:?}, which cannot appear in a device path."
    )));
  }
  Ok(())
}

/// Options for [`push`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct PushOptions {
  /// `--sync`: adb's own flag, "only push files that have different timestamps
  /// on the host than the device". Turns a re-push of a large tree into a no-op.
  pub only_if_newer: bool,
}

/// Options for [`pull`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct PullOptions {
  /// `-a`: "preserve file timestamp and mode", per `adb --help`.
  pub preserve_metadata: bool,
}

/// Build the argv for `adb push`. Pure.
pub fn push_args(options: PushOptions, local: &str, remote: &str) -> Vec<String> {
  let mut args = vec!["push".to_string()];
  if options.only_if_newer {
    args.push("--sync".to_string());
  }
  args.push(local.to_string());
  args.push(remote.to_string());
  args
}

/// Build the argv for `adb pull`. Pure.
pub fn pull_args(options: PullOptions, remote: &str, local: &str) -> Vec<String> {
  let mut args = vec!["pull".to_string()];
  if options.preserve_metadata {
    args.push("-a".to_string());
  }
  args.push(remote.to_string());
  args.push(local.to_string());
  args
}

/// Copy a host file or directory onto the device.
pub async fn push(
  adb: &Adb,
  serial: &Serial,
  local: &Path,
  remote: &str,
  options: PushOptions,
) -> Result<TransferOutcome, AdbError> {
  push_as(adb, serial, local, remote, options, &unique_id("push")).await
}

/// [`push`], under an id that [`stop`] can end.
pub async fn push_as(
  adb: &Adb,
  serial: &Serial,
  local: &Path,
  remote: &str,
  options: PushOptions,
  id: &str,
) -> Result<TransferOutcome, AdbError> {
  if !local.exists() {
    return Err(AdbError::Io(format!(
      "{} does not exist, so there is nothing to push.",
      local.display()
    )));
  }
  validate_remote_path(remote)?;
  let local_text = local.to_string_lossy().into_owned();
  let args = push_args(options, &local_text, remote);
  let deadline = deadline_for(host_size(local));
  let captured = run(adb, serial, &args, id, deadline).await?;
  finish(captured, "push")
}

/// Copy a file or directory off the device.
///
/// The destination's parent is created first: `adb pull` into a directory that
/// does not exist fails with a `stat` error that reads as though the *remote*
/// path were missing.
pub async fn pull(
  adb: &Adb,
  serial: &Serial,
  remote: &str,
  local: &Path,
  options: PullOptions,
) -> Result<TransferOutcome, AdbError> {
  pull_as(adb, serial, remote, local, options, &unique_id("pull")).await
}

/// [`pull`], under an id that [`stop`] can end.
pub async fn pull_as(
  adb: &Adb,
  serial: &Serial,
  remote: &str,
  local: &Path,
  options: PullOptions,
  id: &str,
) -> Result<TransferOutcome, AdbError> {
  validate_remote_path(remote)?;
  if let Some(parent) = local.parent().filter(|p| !p.as_os_str().is_empty()) {
    std::fs::create_dir_all(parent).map_err(|e| {
      AdbError::Io(format!(
        "Cannot create {} to pull into: {e}",
        parent.display()
      ))
    })?;
  }
  let local_text = local.to_string_lossy().into_owned();
  let args = pull_args(options, remote, &local_text);
  let deadline = deadline_for(remote_size(adb, serial, remote).await);
  let captured = run(adb, serial, &args, id, deadline).await?;
  finish(captured, "pull")
}

fn unique_id(verb: &str) -> String {
  format!("{verb}:{}", uuid::Uuid::new_v4())
}

/// Collects a transfer's output and hands over the end of it.
struct Collect {
  stdout: Mutex<Vec<String>>,
  done: Mutex<Option<tokio::sync::oneshot::Sender<StreamClosed>>>,
}

impl StreamSink for Collect {
  fn batch(&self, batch: StreamBatch) {
    if let Ok(mut stdout) = self.stdout.lock() {
      stdout.extend(batch.lines.into_iter().map(|line| line.text));
    }
  }

  fn closed(&self, closed: StreamClosed) {
    let sender = self.done.lock().ok().and_then(|mut done| done.take());
    if let Some(sender) = sender {
      let _ = sender.send(closed);
    }
  }
}

/// Run a transfer as a stream: no fixed deadline, and [`stop`] can end it.
async fn run(
  adb: &Adb,
  serial: &Serial,
  args: &[String],
  id: &str,
  deadline: Duration,
) -> Result<Captured, AdbError> {
  super::refuse_if_paused(serial)?;
  let verb = args.first().cloned().unwrap_or_default();
  let (sender, receiver) = tokio::sync::oneshot::channel();
  let sink = Arc::new(Collect {
    stdout: Mutex::new(Vec::new()),
    done: Mutex::new(Some(sender)),
  });
  stream::start(
    adb,
    stream::registry(),
    serial,
    stream::StreamRequest {
      id,
      label: "transfer",
      args,
      options: stream::StreamOptions::default(),
    },
    Arc::clone(&sink) as Arc<dyn StreamSink>,
  )?;
  let closed = match tokio::time::timeout(deadline, receiver).await {
    Ok(Ok(closed)) => closed,
    Ok(Err(_)) => {
      return Err(AdbError::Io(format!(
        "adb {verb} ended without saying how it went."
      )));
    }
    Err(_) => {
      stream::registry().stop(id);
      return Err(AdbError::Launch(RunError::TimedOut(deadline)));
    }
  };
  if closed.stopped_by_us {
    return Err(AdbError::Stopped { verb });
  }
  let stdout = sink
    .stdout
    .lock()
    .map(|lines| lines.join("\n"))
    .unwrap_or_default();
  Ok(Captured {
    code: closed.exit_code,
    stdout: stdout.into_bytes(),
    stderr: closed.stderr.into_bytes(),
    truncated: false,
  })
}

/// Turn a finished transfer into an outcome, refusing to call a non-zero exit a
/// success however encouraging the summary line looks.
fn finish(captured: Captured, verb: &str) -> Result<TransferOutcome, AdbError> {
  let detail = captured.combined_text();
  // `require` consumes the capture and turns a non-zero exit into the error
  // carrying whatever adb said. The summary is only read once it has passed.
  captured.require(verb)?;
  Ok(TransferOutcome::from(
    parse::parse_transfer_summary(&detail),
    detail,
  ))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_default_push_is_just_the_two_paths() {
    assert_eq!(
      push_args(PushOptions::default(), "/tmp/a.txt", "/sdcard/a.txt"),
      vec!["push", "/tmp/a.txt", "/sdcard/a.txt"]
    );
  }

  /// `--sync` is adb's own flag: "only push files that have different
  /// timestamps on the host than the device".
  #[test]
  fn only_if_newer_becomes_the_sync_flag() {
    assert_eq!(
      push_args(
        PushOptions {
          only_if_newer: true
        },
        "/tmp/dir",
        "/sdcard/dir"
      ),
      vec!["push", "--sync", "/tmp/dir", "/sdcard/dir"]
    );
  }

  /// `-a` is "preserve file timestamp and mode", and the remote path comes
  /// first: `pull [-a] REMOTE... LOCAL`.
  #[test]
  fn a_pull_puts_the_remote_path_first() {
    assert_eq!(
      pull_args(PullOptions::default(), "/sdcard/a.txt", "/tmp/a.txt"),
      vec!["pull", "/sdcard/a.txt", "/tmp/a.txt"]
    );
    assert_eq!(
      pull_args(
        PullOptions {
          preserve_metadata: true
        },
        "/sdcard/a.txt",
        "/tmp/a.txt"
      ),
      vec!["pull", "-a", "/sdcard/a.txt", "/tmp/a.txt"]
    );
  }

  #[test]
  fn a_remote_path_that_adb_would_read_as_an_option_is_refused() {
    let error = validate_remote_path("-a").expect_err("must refuse");
    assert!(error.to_string().contains("option"), "{error}");
  }

  #[test]
  fn an_empty_or_control_bearing_remote_path_is_refused() {
    assert!(validate_remote_path("").is_err());
    assert!(validate_remote_path("   ").is_err());
    assert!(
      validate_remote_path("/sdcard/a\nb").is_err(),
      "a newline would split the summary line this module parses"
    );
    assert!(validate_remote_path("/sdcard/a\rb").is_err());
  }

  /// Spaces, brackets and other awkward characters are fine: the sync protocol
  /// delivers the path verbatim, with no shell in between.
  #[test]
  fn an_awkward_but_legal_remote_path_is_accepted() {
    for path in [
      "/sdcard/Download/my file.txt",
      "/data/app/~~Lj6MB4e9NK_druKqvaPEeA==/base.apk",
      "/sdcard/Music/AC;DC.mp3",
      "/sdcard/$HOME",
    ] {
      assert!(validate_remote_path(path).is_ok(), "{path} must be allowed");
    }
  }

  #[test]
  fn a_summary_becomes_an_outcome() {
    let outcome = TransferOutcome::from(
      parse::parse_transfer_summary(
        "/tmp/t.txt: 1 file pushed, 0 skipped. 0.0 MB/s (15 bytes in 0.001s)",
      ),
      "detail".to_string(),
    );
    assert_eq!(outcome.files, 1);
    assert_eq!(outcome.bytes, Some(15));
    assert_eq!(outcome.detail, "detail");
  }

  #[test]
  fn a_missing_summary_degrades_to_zero_rather_than_failing() {
    let outcome = TransferOutcome::from(None, "nothing to report".to_string());
    assert_eq!(outcome.files, 0);
    assert_eq!(outcome.bytes, None);
  }

  /// The bug this guards: `push` to a read-only path prints
  /// `1 file pushed, 0 skipped.` on stderr and THEN the error, exiting 1.
  /// Reading the summary alone reports a write that never landed.
  #[test]
  fn a_failed_push_is_an_error_even_though_it_printed_a_summary() {
    let captured = Captured {
      code: Some(1),
      stdout: Vec::new(),
      stderr: b"/tmp/t.txt: 1 file pushed, 0 skipped. 0.2 MB/s (15 bytes in 0.000s)\nadb: error: failed to copy '/tmp/t.txt' to '/system/nope/t.txt': remote secure_mkdirs() failed: Read-only file system\n".to_vec(),
      truncated: false,
    };
    let error = finish(captured, "push").expect_err("a non-zero exit is a failure");
    let message = error.to_string();
    assert!(message.contains("Read-only file system"), "{message}");
    assert!(message.contains("push"), "{message}");
  }

  /// A 600 s ceiling stopped large files half way. The deadline follows the
  /// size and never drops below the old one.
  #[test]
  fn the_deadline_grows_with_the_size() {
    assert_eq!(deadline_for(Some(15)), TRANSFER_TIMEOUT);
    let ten_gib = deadline_for(Some(10 * 1024 * 1024 * 1024));
    assert_eq!(ten_gib, Duration::from_secs(60 + 10 * 1024));
    assert!(ten_gib > TRANSFER_TIMEOUT);
    assert_eq!(deadline_for(None), UNKNOWN_SIZE_DEADLINE);
  }

  #[test]
  fn stat_output_names_a_file_a_folder_or_nothing() {
    assert_eq!(
      parse_remote_kind("regular file 15\n", true),
      RemoteKind::File { bytes: 15 }
    );
    assert_eq!(
      parse_remote_kind("regular empty file 0\n", true),
      RemoteKind::File { bytes: 0 }
    );
    assert_eq!(
      parse_remote_kind("directory 3452\n", true),
      RemoteKind::Folder
    );
    assert_eq!(
      parse_remote_kind("", false),
      RemoteKind::Missing,
      "stat: '/sdcard/x': No such file or directory"
    );
  }

  #[test]
  fn the_host_size_of_a_folder_is_the_sum_of_its_files() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("a"), b"12345").expect("write");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    std::fs::write(dir.path().join("sub/b"), b"123").expect("write");
    assert_eq!(host_size(dir.path()), Some(8));
    assert_eq!(host_size(&dir.path().join("a")), Some(5));
    assert_eq!(host_size(&dir.path().join("gone")), None);
  }

  #[test]
  fn a_clean_push_reports_what_it_moved() {
    let captured = Captured {
      code: Some(0),
      stdout: Vec::new(),
      stderr: b"/tmp/t.txt: 1 file pushed, 0 skipped. 0.0 MB/s (15 bytes in 0.001s)\n".to_vec(),
      truncated: false,
    };
    let outcome = finish(captured, "push").expect("clean");
    assert_eq!(outcome.files, 1);
    assert_eq!(outcome.bytes, Some(15));
    assert!(
      outcome.detail.contains("1 file pushed"),
      "the summary is on stderr, so both streams must be read"
    );
  }
}
