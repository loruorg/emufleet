//! Download, verify, and install one repository package.
//!
//! Four properties this module is responsible for, each of which was a real
//! defect before:
//!
//! * **The live install is never destroyed on failure.** Extraction lands in a
//!   sibling staging directory and is swapped into place only once it is
//!   complete. The previous code ran `let _ = fs::remove_dir_all(&target)`
//!   *before* extracting, with the error discarded, so a full disk, an AV lock
//!   or a crash left a working emulator or system image gone. On Windows the
//!   delete failed outright while `adb.exe`/`emulator.exe` held handles and the
//!   code walked on into per-file sharing violations.
//! * **Transient network faults are retried.** A single reset chunk used to
//!   abort the whole install.
//! * **Hashing never blocks the async runtime.** A 1.6 GB archive takes seconds
//!   to digest; doing that on a tokio worker stalled the sibling parallel
//!   downloads and every IPC call.
//! * **One archive is fetched once.** Two installs of the same archive appended
//!   to the same `<cache>/sha1-*.zip.part` concurrently, interleaving writes
//!   and burning gigabytes on a download that could only fail its checksum.
//! * **The cache holds only unfinished work.** A finished install deletes its
//!   archive; a cancelled one deletes its partial file. A paused one keeps it,
//!   and so does one that a quit or a crash stopped, so it can continue.
//!
//! Unpacking and the atomic swap are in [`crate::sdk::unpack`].

use crate::paths;
use crate::runtime::proc::hidden_command;
use crate::sdk::api_level::ApiLevel;
use crate::sdk::cache;
use crate::sdk::licenses::License;
use crate::sdk::repository::{
  Archive, ChecksumKind, FetchError, MAX_ATTEMPTS, Package, Revision, http_client, retry_delay,
  status_is_transient,
};
use crate::sdk::slots::install_slots;
use crate::sdk::throttle::Throttle;
use crate::sdk::unpack;
use futures_util::StreamExt;
use serde::Serialize;
use std::collections::HashSet;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::io::AsyncWriteExt;
use tokio::sync::{Semaphore, watch};
use tokio::time::timeout;

const STREAM_STALL_TIMEOUT: Duration = Duration::from_secs(60);
/// Deadline for the response head. `connect_timeout` does not cover a captive
/// portal that completes the TCP handshake and then never answers.
const SEND_DEADLINE: Duration = Duration::from_secs(45);

/// Observed compression of a system image: a 1.61 GB archive expands past
/// 4.2 GB, i.e. ~2.6x. Expressed as a fraction to keep the arithmetic integral.
const EXPANSION_NUMERATOR: u64 = 26;
const EXPANSION_DENOMINATOR: u64 = 10;
/// The same 1.2x head-room factor the Android emulator applies to its own disk
/// estimates.
const SAFETY_NUMERATOR: u64 = 12;
const SAFETY_DENOMINATOR: u64 = 10;

/// The event every install reports on.
pub const PROGRESS_EVENT: &str = "package-progress";

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InstallPhase {
  /// Accepted and waiting for an install slot ([`crate::sdk::slots`]).
  Queued,
  Download,
  Verify,
  /// Unpacking. `bytes` and `total` count the unpacked bytes, not the archive.
  Extract,
  Done,
  Cancelled,
  /// Stopped by the user with its partial download kept. Terminal for this
  /// run; Resume starts a new run that continues from the kept bytes.
  Paused,
  /// Broke, with the reason. Terminal, exactly like `Done` and `Cancelled`.
  ///
  /// Every install has to end with an event. A caller that awaits the command
  /// learns of a failure from the rejection, but nothing else does — and the
  /// bootstrap installs several packages behind one command, so a package that
  /// broke used to leave a row transferring forever in every surface watching
  /// the event stream.
  Failed,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstallProgress {
  pub package: String,
  pub phase: InstallPhase,
  pub bytes: Option<u64>,
  pub total: Option<u64>,
  pub message: String,
}

/// Bytes downloaded for each package of this session. The setup API reads it:
/// an event reaches only the windows.
fn downloaded() -> &'static Mutex<HashMap<String, u64>> {
  static DOWNLOADED: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
  DOWNLOADED.get_or_init(Mutex::default)
}

/// The bytes downloaded so far for `packages`.
pub fn downloaded_bytes(packages: &[String]) -> u64 {
  let known = downloaded().lock().unwrap_or_else(|e| e.into_inner());
  packages
    .iter()
    .filter_map(|package| known.get(package))
    .sum()
}

pub(crate) fn emit(app: Option<&AppHandle>, payload: InstallProgress) {
  if payload.phase == InstallPhase::Download
    && let Some(bytes) = payload.bytes
  {
    downloaded()
      .lock()
      .unwrap_or_else(|e| e.into_inner())
      .insert(payload.package.clone(), bytes);
  }
  if let Some(app) = app {
    let _ = app.emit(PROGRESS_EVENT, payload);
  }
}

// ---------------------------------------------------------------------------
// Cancellation
// ---------------------------------------------------------------------------

/// A cooperative cancellation flag shared by everything working on one install.
///
/// Hand-rolled on `tokio::sync::watch` because `tokio-util` (which supplies the
/// usual `CancellationToken`) is not a dependency of this crate.
#[derive(Debug, Clone)]
pub struct CancellationToken {
  sender: Arc<watch::Sender<bool>>,
}

impl Default for CancellationToken {
  fn default() -> Self {
    Self::new()
  }
}

impl CancellationToken {
  pub fn new() -> Self {
    let (sender, _) = watch::channel(false);
    Self {
      sender: Arc::new(sender),
    }
  }

  /// Request cancellation. Idempotent.
  ///
  /// `send_replace`, not `send`: `send` returns `Err` and changes **nothing**
  /// when no receiver is currently subscribed, which is the normal state here
  /// (receivers are created on demand by [`cancelled`](Self::cancelled)). Using
  /// `send` made `cancel()` a silent no-op.
  pub fn cancel(&self) {
    self.sender.send_replace(true);
  }

  pub fn is_cancelled(&self) -> bool {
    *self.sender.borrow()
  }

  /// Resolve once cancellation is requested. Resolves immediately if it already
  /// has been.
  pub async fn cancelled(&self) {
    let mut receiver = self.sender.subscribe();
    if *receiver.borrow() {
      return;
    }
    while receiver.changed().await.is_ok() {
      if *receiver.borrow() {
        return;
      }
    }
    // Every sender dropped: nothing can cancel us any more, so never resolve.
    std::future::pending::<()>().await
  }

  fn check(&self) -> Result<(), String> {
    if self.is_cancelled() {
      return Err(CANCELLED.to_string());
    }
    Ok(())
  }
}

/// Sentinel error text for a user-requested cancellation, so callers can tell
/// it apart from a genuine failure.
pub const CANCELLED: &str = "install cancelled";

pub fn is_cancellation(error: &str) -> bool {
  error == CANCELLED
}

/// Error text for an install the user paused.
pub const PAUSED: &str = "install paused";

/// Process-wide install coordination.
///
/// Kept as a module-level singleton rather than Tauri managed state because
/// registering managed state means editing `lib.rs`, which this change does not
/// own. The registry has no configuration, so a singleton is equivalent.
#[derive(Default)]
struct Registry {
  /// Cancellation token per in-flight package path.
  tokens: Mutex<HashMap<String, CancellationToken>>,
  /// One permit per archive checksum, so an archive is downloaded once even if
  /// two packages or two clicks ask for it at the same moment.
  archive_locks: Mutex<HashMap<String, Arc<Semaphore>>>,
  /// Packages the user paused. Their stop keeps the partial download.
  paused: Mutex<HashSet<String>>,
}

fn registry() -> &'static Registry {
  static REGISTRY: OnceLock<Registry> = OnceLock::new();
  REGISTRY.get_or_init(Registry::default)
}

/// Register (or reuse) the cancellation token for `package_path`.
pub fn begin_install(package_path: &str) -> CancellationToken {
  let mut tokens = match registry().tokens.lock() {
    Ok(guard) => guard,
    Err(poisoned) => poisoned.into_inner(),
  };
  tokens
    .entry(package_path.to_string())
    .or_insert_with(CancellationToken::new)
    .clone()
}

/// Drop the cancellation token for `package_path`. Always call this when an
/// install finishes, however it finished, or a later `cancel_install` will
/// report success against a token nothing is listening to.
pub fn end_install(package_path: &str) {
  if let Ok(mut tokens) = registry().tokens.lock() {
    tokens.remove(package_path);
  }
  if let Ok(mut paused) = registry().paused.lock() {
    paused.remove(package_path);
  }
}

/// Pause an in-flight install: stop it and keep its partial download, so a
/// later install of the same package continues from there. Returns false when
/// nothing is running for that package.
pub fn pause_install(package_path: &str) -> bool {
  if let Ok(mut paused) = registry().paused.lock() {
    paused.insert(package_path.to_string());
  }
  let stopped = cancel_install(package_path);
  if !stopped && let Ok(mut paused) = registry().paused.lock() {
    paused.remove(package_path);
  }
  stopped
}

fn is_paused(package_path: &str) -> bool {
  registry()
    .paused
    .lock()
    .is_ok_and(|paused| paused.contains(package_path))
}

/// Cancel an in-flight install. Returns false when nothing is running for that
/// package.
pub fn cancel_install(package_path: &str) -> bool {
  let tokens = match registry().tokens.lock() {
    Ok(guard) => guard,
    Err(poisoned) => poisoned.into_inner(),
  };
  match tokens.get(package_path) {
    Some(token) => {
      token.cancel();
      true
    }
    None => false,
  }
}

/// Package paths with an install currently registered.
pub fn installs_in_flight() -> Vec<String> {
  registry()
    .tokens
    .lock()
    .map(|tokens| {
      let mut paths: Vec<String> = tokens.keys().cloned().collect();
      paths.sort();
      paths
    })
    .unwrap_or_default()
}

fn archive_lock(cache_key: &str) -> Arc<Semaphore> {
  let mut locks = match registry().archive_locks.lock() {
    Ok(guard) => guard,
    Err(poisoned) => poisoned.into_inner(),
  };
  locks
    .entry(cache_key.to_string())
    .or_insert_with(|| Arc::new(Semaphore::new(1)))
    .clone()
}

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

fn extraction_parent(sdk_root: &Path, package_path: &str) -> PathBuf {
  let parts: Vec<&str> = package_path.split(';').collect();
  let mut dir = sdk_root.to_path_buf();
  for part in parts.iter().take(parts.len().saturating_sub(1)) {
    dir = dir.join(part);
  }
  dir
}

pub fn install_target_dir(sdk_root: &Path, package_path: &str) -> PathBuf {
  let mut dir = sdk_root.to_path_buf();
  for part in package_path.split(';') {
    dir = dir.join(part);
  }
  dir
}

fn parse_total_from_content_range(value: &str) -> Option<u64> {
  let after_slash = value.split('/').nth(1)?.trim();
  if after_slash == "*" {
    return None;
  }
  after_slash.parse::<u64>().ok()
}

// ---------------------------------------------------------------------------
// Free space
// ---------------------------------------------------------------------------

/// Bytes an archive is expected to occupy once extracted.
pub fn estimated_extracted_bytes(archive_size: u64) -> u64 {
  archive_size
    .saturating_mul(EXPANSION_NUMERATOR)
    .saturating_div(EXPANSION_DENOMINATOR)
}

/// Free bytes an install needs before it starts.
///
/// The expanded payload plus the emulator's own 1.2x safety factor, plus the
/// archive itself when it is not already in the cache.
pub fn required_free_bytes(archive_size: u64, archive_already_cached: bool) -> u64 {
  let expanded = estimated_extracted_bytes(archive_size)
    .saturating_mul(SAFETY_NUMERATOR)
    .saturating_div(SAFETY_DENOMINATOR);
  if archive_already_cached {
    expanded
  } else {
    expanded.saturating_add(archive_size)
  }
}

/// Parse the `Available` column of POSIX `df -Pk` output, in 1024-byte blocks.
///
/// `df -P` guarantees one record per filesystem on a single logical line, so
/// the last line with at least six fields is the answer.
///
/// Compiled only where it is used. The Windows build reads free space from
/// PowerShell instead, and an unused parser there would be dead code.
#[cfg(any(not(target_os = "windows"), test))]
fn parse_df_available_kb(stdout: &str) -> Option<u64> {
  stdout
    .lines()
    .skip(1)
    .filter_map(|line| {
      let fields: Vec<&str> = line.split_whitespace().collect();
      if fields.len() < 6 {
        return None;
      }
      fields[3].parse::<u64>().ok()
    })
    .last()
}

/// Parse the free-byte count PowerShell reports for a drive.
///
/// Windows-only in a normal build, but always compiled under `cfg(test)` so
/// the format stays covered on every platform's test run.
#[cfg(any(target_os = "windows", test))]
fn parse_powershell_free(stdout: &str) -> Option<u64> {
  stdout
    .lines()
    .map(str::trim)
    .find(|line| !line.is_empty())
    .and_then(|line| line.parse::<u64>().ok())
}

/// Free bytes on the filesystem holding `path`, or `None` when it cannot be
/// determined.
///
/// Shelling out is deliberate: `std::fs::available_space` is not stable on the
/// pinned toolchain, and the direct `statvfs`/`GetDiskFreeSpaceEx` calls need
/// `libc`/`windows-sys` plus `unsafe`, which this crate forbids crate-wide.
/// An unknown result never blocks an install.
pub fn free_space_bytes(path: &Path) -> Option<u64> {
  // Probe the nearest existing ancestor: the install target usually does not
  // exist yet.
  let mut probe = path;
  while !probe.exists() {
    probe = probe.parent()?;
  }

  #[cfg(not(target_os = "windows"))]
  {
    let output = hidden_command("df").arg("-Pk").arg(probe).output().ok()?;
    if !output.status.success() {
      return None;
    }
    let kb = parse_df_available_kb(&String::from_utf8_lossy(&output.stdout))?;
    Some(kb.saturating_mul(1024))
  }

  #[cfg(target_os = "windows")]
  {
    // `hidden_command` already carries CREATE_NO_WINDOW, so this background
    // probe never flashes a console.
    let script = format!(
      "(Get-PSDrive -Name ((Get-Item -LiteralPath '{}').PSDrive.Name)).Free",
      probe.display().to_string().replace('\'', "''")
    );
    let output = hidden_command("powershell")
      .args(["-NoProfile", "-NonInteractive", "-Command", &script])
      .output()
      .ok()?;
    if !output.status.success() {
      return None;
    }
    parse_powershell_free(&String::from_utf8_lossy(&output.stdout))
  }
}

/// Human-readable byte count for progress messages and errors.
pub fn format_bytes(bytes: u64) -> String {
  const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
  let mut value = bytes as f64;
  let mut unit = 0;
  while value >= 1024.0 && unit + 1 < UNITS.len() {
    value /= 1024.0;
    unit += 1;
  }
  if unit == 0 {
    format!("{bytes} {}", UNITS[0])
  } else {
    format!("{value:.1} {}", UNITS[unit])
  }
}

/// Refuse an install that visibly cannot fit. Unknown free space passes.
fn check_free_space(
  target_parent: &Path,
  archive_size: u64,
  archive_already_cached: bool,
) -> Result<(), String> {
  let required = required_free_bytes(archive_size, archive_already_cached);
  let Some(available) = free_space_bytes(target_parent) else {
    log::debug!("free space unknown for {}", target_parent.display());
    return Ok(());
  };
  if available >= required {
    return Ok(());
  }
  Err(format!(
    "not enough disk space at {}: {} free, about {} needed (a {} archive expands to roughly {})",
    target_parent.display(),
    format_bytes(available),
    format_bytes(required),
    format_bytes(archive_size),
    format_bytes(estimated_extracted_bytes(archive_size)),
  ))
}

// ---------------------------------------------------------------------------
// Download
// ---------------------------------------------------------------------------

async fn download_attempt(
  app: Option<&AppHandle>,
  archive: &Archive,
  package_path: &str,
  dest: &Path,
  cancel: &CancellationToken,
) -> Result<(), FetchError> {
  let client = http_client().map_err(FetchError::Permanent)?;

  let mut existing_size: u64 = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);

  let mut request = client.get(&archive.url);
  if existing_size > 0 {
    request = request.header("Range", format!("bytes={existing_size}-"));
  }
  let mut response = timeout(SEND_DEADLINE, request.send())
    .await
    .map_err(|_| FetchError::Transient(format!("no response within {SEND_DEADLINE:?}")))?
    .map_err(|e| FetchError::Transient(format!("download {}: {e}", archive.url)))?;

  if response.status().as_u16() == 416 && existing_size > 0 {
    log::warn!(
      "{} returned 416 for Range bytes={existing_size}-, restarting download from 0",
      archive.url
    );
    let _ = std::fs::remove_file(dest);
    existing_size = 0;
    response = timeout(SEND_DEADLINE, client.get(&archive.url).send())
      .await
      .map_err(|_| FetchError::Transient(format!("no response within {SEND_DEADLINE:?}")))?
      .map_err(|e| FetchError::Transient(format!("download {}: {e}", archive.url)))?;
  }

  let status = response.status();
  if !(status.is_success() || status.as_u16() == 206) {
    let message = format!("download {}: HTTP {status}", archive.url);
    return Err(if status_is_transient(status.as_u16()) {
      FetchError::Transient(message)
    } else {
      FetchError::Permanent(message)
    });
  }

  let resumed = status.as_u16() == 206;
  let mut total = if resumed {
    response
      .headers()
      .get(reqwest::header::CONTENT_RANGE)
      .and_then(|v| v.to_str().ok())
      .and_then(parse_total_from_content_range)
      .or_else(|| response.content_length().map(|len| existing_size + len))
      .unwrap_or(archive.size)
  } else {
    response.content_length().unwrap_or(archive.size)
  };
  if total < archive.size {
    total = archive.size;
  }

  if !resumed && existing_size > 0 {
    log::info!(
      "{} server returned 200 instead of 206; discarding partial and restarting",
      archive.url
    );
    let _ = std::fs::remove_file(dest);
    existing_size = 0;
  }

  if existing_size > 0 && existing_size >= total {
    emit(
      app,
      InstallProgress {
        package: package_path.to_string(),
        phase: InstallPhase::Download,
        bytes: Some(existing_size),
        total: Some(total),
        message: "already complete".to_string(),
      },
    );
    return Ok(());
  }

  let mut file = if existing_size > 0 {
    tokio::fs::OpenOptions::new()
      .append(true)
      .open(dest)
      .await
      .map_err(|e| FetchError::Permanent(format!("open {} for append: {e}", dest.display())))?
  } else {
    tokio::fs::File::create(dest)
      .await
      .map_err(|e| FetchError::Permanent(format!("create {}: {e}", dest.display())))?
  };

  let mut downloaded: u64 = existing_size;
  let mut throttle = Throttle::default();
  let mut stream = response.bytes_stream();

  emit(
    app,
    InstallProgress {
      package: package_path.to_string(),
      phase: InstallPhase::Download,
      bytes: Some(downloaded),
      total: Some(total),
      message: if existing_size > 0 {
        format!("resuming from {existing_size} bytes")
      } else {
        String::new()
      },
    },
  );

  loop {
    if cancel.is_cancelled() {
      // Leave the partial file: a resumed install picks it back up.
      let _ = file.flush().await;
      return Err(FetchError::Permanent(CANCELLED.to_string()));
    }
    let next = tokio::select! {
      biased;
      () = cancel.cancelled() => {
        let _ = file.flush().await;
        return Err(FetchError::Permanent(CANCELLED.to_string()));
      }
      next = timeout(STREAM_STALL_TIMEOUT, stream.next()) => next,
    };
    let next = next.map_err(|_| {
      FetchError::Transient(format!(
        "download stalled (no data for {STREAM_STALL_TIMEOUT:?})"
      ))
    })?;
    let Some(chunk) = next else { break };
    let chunk = chunk.map_err(|e| FetchError::Transient(format!("download chunk: {e}")))?;
    file
      .write_all(&chunk)
      .await
      .map_err(|e| FetchError::Permanent(format!("write chunk: {e}")))?;
    downloaded += chunk.len() as u64;
    if throttle.due() {
      emit(
        app,
        InstallProgress {
          package: package_path.to_string(),
          phase: InstallPhase::Download,
          bytes: Some(downloaded),
          total: Some(total),
          message: String::new(),
        },
      );
    }
  }
  file
    .flush()
    .await
    .map_err(|e| FetchError::Permanent(format!("flush {}: {e}", dest.display())))?;
  emit(
    app,
    InstallProgress {
      package: package_path.to_string(),
      phase: InstallPhase::Download,
      bytes: Some(downloaded),
      total: Some(total),
      message: String::new(),
    },
  );
  Ok(())
}

fn file_len(path: &Path) -> u64 {
  fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// Download with retry. Because the transfer resumes from the partial file, a
/// retry continues where the failed attempt stopped rather than restarting.
///
/// The attempt count starts again whenever an attempt moved bytes: three drops
/// spread over a 1.6 GB archive are three separate faults, not one connection
/// that never works.
pub(crate) async fn download_archive(
  app: Option<&AppHandle>,
  archive: &Archive,
  package_path: &str,
  dest: &Path,
  cancel: &CancellationToken,
) -> Result<(), String> {
  let mut attempt = 1;
  loop {
    let before = file_len(dest);
    match download_attempt(app, archive, package_path, dest, cancel).await {
      Ok(()) => return Ok(()),
      Err(error) if !error.is_transient() => return Err(error.message().to_string()),
      Err(error) => {
        cancel.check()?;
        if file_len(dest) > before {
          attempt = 1;
        }
        match retry_delay(attempt) {
          Some(delay) => {
            log::warn!(
              "download {} attempt {attempt}/{MAX_ATTEMPTS} failed ({error}); retrying in {delay:?}",
              archive.url
            );
            emit(
              app,
              InstallProgress {
                package: package_path.to_string(),
                phase: InstallPhase::Download,
                bytes: None,
                total: None,
                message: format!("Connection problem, retrying ({attempt}/{MAX_ATTEMPTS})…"),
              },
            );
            tokio::select! {
              biased;
              () = cancel.cancelled() => return Err(CANCELLED.to_string()),
              () = tokio::time::sleep(delay) => {}
            }
            attempt += 1;
          }
          None => {
            return Err(format!(
              "download {} failed after {MAX_ATTEMPTS} attempts: {error}",
              archive.url
            ));
          }
        }
      }
    }
  }
}

// ---------------------------------------------------------------------------
// Checksums
// ---------------------------------------------------------------------------

fn bytes_to_hex(bytes: &[u8]) -> String {
  use std::fmt::Write;
  let mut s = String::with_capacity(bytes.len() * 2);
  for b in bytes {
    write!(&mut s, "{b:02x}").unwrap_or_default();
  }
  s
}

fn hex_sha1(file_path: &Path) -> Result<String, String> {
  use sha1::{Digest, Sha1};
  let mut f =
    fs::File::open(file_path).map_err(|e| format!("open {}: {e}", file_path.display()))?;
  let mut hasher = Sha1::new();
  let mut buf = [0u8; 64 * 1024];
  loop {
    let n = f.read(&mut buf).map_err(|e| format!("read: {e}"))?;
    if n == 0 {
      break;
    }
    hasher.update(&buf[..n]);
  }
  Ok(bytes_to_hex(&hasher.finalize()))
}

fn hex_sha256(file_path: &Path) -> Result<String, String> {
  use sha2::{Digest, Sha256};
  let mut f =
    fs::File::open(file_path).map_err(|e| format!("open {}: {e}", file_path.display()))?;
  let mut hasher = Sha256::new();
  let mut buf = [0u8; 64 * 1024];
  loop {
    let n = f.read(&mut buf).map_err(|e| format!("read: {e}"))?;
    if n == 0 {
      break;
    }
    hasher.update(&buf[..n]);
  }
  Ok(bytes_to_hex(&hasher.finalize()))
}

/// Blocking whole-file digest. Never call this directly from an async fn; use
/// [`verify_checksum_async`], which moves it onto the blocking pool.
pub fn verify_checksum(file_path: &Path, kind: ChecksumKind, expected: &str) -> Result<(), String> {
  let actual = match kind {
    ChecksumKind::Sha1 => hex_sha1(file_path)?,
    ChecksumKind::Sha256 => hex_sha256(file_path)?,
  };
  if actual.eq_ignore_ascii_case(expected) {
    Ok(())
  } else {
    Err(format!(
      "checksum mismatch: expected {expected}, got {actual}",
    ))
  }
}

/// Digest a file on the blocking pool. Hashing a 1.6 GB archive occupies a core
/// for seconds; on a runtime worker that stalls every other download and all
/// IPC.
pub async fn verify_checksum_async(
  file_path: &Path,
  kind: ChecksumKind,
  expected: &str,
) -> Result<(), String> {
  let path = file_path.to_path_buf();
  let expected = expected.to_string();
  tokio::task::spawn_blocking(move || verify_checksum(&path, kind, &expected))
    .await
    .map_err(|e| format!("verify task: {e}"))?
}

fn checksum_cache_key(kind: ChecksumKind, checksum: &str) -> Result<String, String> {
  let checksum = checksum.trim().to_ascii_lowercase();
  let expected_len = match kind {
    ChecksumKind::Sha1 => 40,
    ChecksumKind::Sha256 => 64,
  };
  if checksum.len() != expected_len || !checksum.bytes().all(|byte| byte.is_ascii_hexdigit()) {
    return Err(format!("invalid archive checksum: {checksum}"));
  }
  let prefix = match kind {
    ChecksumKind::Sha1 => "sha1",
    ChecksumKind::Sha256 => "sha256",
  };
  Ok(format!("{prefix}-{checksum}"))
}

fn archive_cache_path(cache_root: &Path, archive: &Archive) -> Result<PathBuf, String> {
  Ok(
    cache_root
      .join(checksum_cache_key(
        archive.checksum_type,
        &archive.checksum,
      )?)
      .with_extension("zip"),
  )
}

fn partial_archive_path(cached_archive: &Path) -> PathBuf {
  cached_archive.with_extension("zip.part")
}

// ---------------------------------------------------------------------------
// Installed-version metadata
// ---------------------------------------------------------------------------

/// Name of the key/value file every Android SDK package carries.
pub const SOURCE_PROPERTIES: &str = "source.properties";
/// Name of the XML descriptor Android Studio and Gradle read.
pub const PACKAGE_XML: &str = "package.xml";

/// Parse a `source.properties` file into its key/value pairs.
///
/// The format is Java properties restricted to `key=value` lines; `#` and `!`
/// start a comment. Verified against the real files in an Android Studio SDK.
pub fn parse_source_properties(contents: &str) -> BTreeMap<String, String> {
  contents
    .lines()
    .map(str::trim)
    .filter(|line| !line.is_empty() && !line.starts_with('#') && !line.starts_with('!'))
    .filter_map(|line| line.split_once('='))
    .map(|(key, value)| (key.trim().to_string(), value.trim().to_string()))
    .collect()
}

/// What an installed package records about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct InstalledMetadata {
  pub revision: Option<Revision>,
  pub api_level: Option<ApiLevel>,
  pub abi: Option<String>,
  pub tag_id: Option<String>,
  pub description: Option<String>,
}

/// Read `source.properties` from an installed package directory.
pub fn read_installed_metadata(package_dir: &Path) -> Option<InstalledMetadata> {
  let contents = fs::read_to_string(package_dir.join(SOURCE_PROPERTIES)).ok()?;
  Some(metadata_from_properties(&parse_source_properties(
    &contents,
  )))
}

fn metadata_from_properties(props: &BTreeMap<String, String>) -> InstalledMetadata {
  InstalledMetadata {
    revision: props.get("Pkg.Revision").and_then(|v| Revision::parse(v)),
    // Real installed images carry `AndroidVersion.ApiLevel=36.1`, which is
    // exactly why the level cannot be an integer.
    api_level: props
      .get("AndroidVersion.ApiLevel")
      .and_then(|v| ApiLevel::parse(v)),
    abi: props.get("SystemImage.Abi").cloned(),
    tag_id: props.get("SystemImage.TagId").cloned(),
    description: props.get("Pkg.Desc").cloned(),
  }
}

/// Split a system-image package path into `(api, tag, abi)`.
fn system_image_parts(package_path: &str) -> Option<(ApiLevel, &str, &str)> {
  let parts: Vec<&str> = package_path.split(';').collect();
  if parts.len() != 4 || parts[0] != "system-images" {
    return None;
  }
  Some((ApiLevel::from_dir_name(parts[1])?, parts[2], parts[3]))
}

/// Render the `source.properties` written next to an installed package.
///
/// Only fields derivable with certainty are emitted: the revision from the
/// manifest, and for a system image the api level, tag and ABI, all read
/// straight out of the package path. Values the manifest does not give us
/// (extension level, GPU support, dependencies) are omitted rather than
/// invented.
pub fn render_source_properties(package: &Package) -> String {
  let mut lines = vec![
    "Pkg.UserSrc=false".to_string(),
    format!("Pkg.Revision={}", package.revision),
    format!("Pkg.Path={}", package.path),
  ];
  if !package.display_name.is_empty() {
    lines.push(format!("Pkg.Desc={}", package.display_name));
  }
  if let Some((api, tag, abi)) = system_image_parts(&package.path) {
    lines.push(format!("AndroidVersion.ApiLevel={api}"));
    // Only for an `android-<n>-ext<m>` path, where the extension level is
    // part of the package id and so known exactly. A real installed image
    // records this same key.
    if api.extension() > 0 {
      lines.push(format!("AndroidVersion.ExtensionLevel={}", api.extension()));
    }
    lines.push(format!("SystemImage.Abi={abi}"));
    lines.push(format!("SystemImage.TagId={tag}"));
  }
  let mut out = lines.join("\n");
  out.push('\n');
  out
}

fn xml_escape(value: &str) -> String {
  quick_xml::escape::escape(value).into_owned()
}

/// Render the `package.xml` descriptor Android Studio and Gradle read back.
///
/// Modelled on a real installed descriptor: an `ns2:repository` root carrying
/// the licence body and one `<localPackage>`.
pub fn render_package_xml(package: &Package, license: Option<&License>) -> String {
  let mut out = String::from(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
     <ns2:repository \
     xmlns:ns2=\"http://schemas.android.com/repository/android/common/02\" \
     xmlns:ns5=\"http://schemas.android.com/repository/android/generic/02\" \
     xmlns:ns12=\"http://schemas.android.com/sdk/android/repo/sys-img2/04\">\n",
  );
  if let Some(license) = license {
    out.push_str(&format!(
      "    <license id=\"{}\" type=\"{}\">{}</license>\n",
      xml_escape(&license.id),
      xml_escape(&license.license_type),
      xml_escape(&license.text)
    ));
  }
  out.push_str(&format!(
    "    <localPackage path=\"{}\" obsolete=\"false\">\n",
    xml_escape(&package.path)
  ));
  match system_image_parts(&package.path) {
    Some((api, tag, abi)) => {
      out.push_str(
        "        <type-details xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
         xsi:type=\"ns12:sysImgDetailsType\">\n",
      );
      out.push_str(&format!(
        "            <api-level>{}</api-level>\n",
        xml_escape(api.as_str())
      ));
      out.push_str(&format!(
        "            <tag>\n                <id>{}</id>\n            </tag>\n",
        xml_escape(tag)
      ));
      out.push_str(&format!("            <abi>{}</abi>\n", xml_escape(abi)));
      out.push_str("        </type-details>\n");
    }
    None => out.push_str(
      "        <type-details xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
       xsi:type=\"ns5:genericDetailsType\"/>\n",
    ),
  }
  out.push_str(&format!(
    "        <revision>\n            <major>{}</major>\n            <minor>{}</minor>\n            \
     <micro>{}</micro>\n        </revision>\n",
    package.revision.major, package.revision.minor, package.revision.micro
  ));
  out.push_str(&format!(
    "        <display-name>{}</display-name>\n",
    xml_escape(&package.display_name)
  ));
  if let Some(id) = &package.license_id {
    out.push_str(&format!(
      "        <uses-license ref=\"{}\"/>\n",
      xml_escape(id)
    ));
  }
  out.push_str("    </localPackage>\n</ns2:repository>\n");
  out
}

/// Write both descriptors into an installed package directory.
fn write_install_metadata(
  target: &Path,
  package: &Package,
  license: Option<&License>,
) -> Result<(), String> {
  fs::write(
    target.join(SOURCE_PROPERTIES),
    render_source_properties(package),
  )
  .map_err(|e| format!("write {SOURCE_PROPERTIES}: {e}"))?;
  fs::write(
    target.join(PACKAGE_XML),
    render_package_xml(package, license),
  )
  .map_err(|e| format!("write {PACKAGE_XML}: {e}"))?;
  Ok(())
}

// ---------------------------------------------------------------------------
// Install
// ---------------------------------------------------------------------------

/// Everything an install needs beyond the package itself.
#[derive(Clone, Default)]
pub struct InstallContext {
  pub app: Option<AppHandle>,
  pub cancel: CancellationToken,
  /// Licence body recorded in `package.xml`, when the manifest declared one.
  pub license: Option<License>,
}

impl InstallContext {
  pub fn new(app: AppHandle, cancel: CancellationToken) -> Self {
    Self {
      app: Some(app),
      cancel,
      license: None,
    }
  }

  pub fn with_license(mut self, license: Option<License>) -> Self {
    self.license = license;
    self
  }

  fn app(&self) -> Option<&AppHandle> {
    self.app.as_ref()
  }
}

/// Install one package. Cancellable, pausable, retried, and safe to run
/// concurrently with another install of the same archive.
pub async fn install_package_with(
  sdk_root: &Path,
  package: &Package,
  archive: &Archive,
  ctx: &InstallContext,
) -> Result<(), String> {
  let partial = partial_path_for(archive);
  let result = install_package_inner(sdk_root, package, archive, ctx).await;
  let result = match result {
    Err(error) if is_cancellation(&error) && is_paused(&package.path) => {
      if let Ok(partial) = &partial {
        cache::mark_paused(partial.parent().unwrap_or(Path::new("")), &package.path);
      }
      Err(PAUSED.to_string())
    }
    Err(error) if is_cancellation(&error) => {
      // Cancel means "I do not want this": the partial download goes too.
      if let Ok(partial) = &partial {
        cache::forget(partial);
      }
      Err(error)
    }
    other => other,
  };
  if let Err(error) = &result {
    // Every install ends with a terminal event, whichever way it ended. A
    // cancelled row stopped on purpose and must not look like a silent
    // failure; a broken one must not look like it is still transferring.
    let (phase, message) = if is_cancellation(error) {
      (InstallPhase::Cancelled, "Install cancelled".to_string())
    } else if error == PAUSED {
      (InstallPhase::Paused, "Paused".to_string())
    } else {
      (InstallPhase::Failed, error.clone())
    };
    let kept = (phase == InstallPhase::Paused)
      .then(|| partial.as_deref().ok().map(file_len))
      .flatten();
    emit(
      ctx.app(),
      InstallProgress {
        package: package.path.clone(),
        phase,
        bytes: kept,
        total: kept.map(|_| archive.size),
        message,
      },
    );
  }
  result
}

/// Where `archive` downloads to.
fn partial_path_for(archive: &Archive) -> Result<PathBuf, String> {
  Ok(partial_archive_path(&archive_cache_path(
    &paths::sdk_archive_cache_dir(),
    archive,
  )?))
}

/// True when `target` already holds `package` at the same revision, so a
/// second request for it (a retry, a resumed launch, two surfaces at once)
/// does nothing.
fn already_installed(target: &Path, package: &Package) -> bool {
  let Some(metadata) = read_installed_metadata(target) else {
    return false;
  };
  let complete = !package.path.starts_with("system-images;") || target.join("system.img").is_file();
  complete && metadata.revision == Some(package.revision)
}

/// Check a downloaded archive, hashing it only when its size is right.
async fn verify_download(partial: &Path, archive: &Archive) -> Result<(), String> {
  let size = file_len(partial);
  if size != archive.size {
    return Err(format!(
      "download is {} but the archive is {}",
      format_bytes(size),
      format_bytes(archive.size)
    ));
  }
  verify_checksum_async(partial, archive.checksum_type, &archive.checksum).await
}

async fn install_package_inner(
  sdk_root: &Path,
  package: &Package,
  archive: &Archive,
  ctx: &InstallContext,
) -> Result<(), String> {
  let app = ctx.app();
  ctx.cancel.check()?;

  // Take an install slot BEFORE the per-archive lock, never after. The two are
  // always acquired in this order, so a task holding an archive lock is always
  // one that already holds a slot and can therefore finish; reversing them lets
  // every slot end up held by a task waiting on an archive lock held by a task
  // waiting for a slot, which is a deadlock.
  //
  // `try_acquire` first so the common case emits nothing: a package only
  // reports itself queued when it is genuinely waiting on another install.
  let slots = install_slots();
  let _slot = match slots.try_acquire() {
    Some(slot) => slot,
    None => {
      emit(
        app,
        InstallProgress {
          package: package.path.clone(),
          phase: InstallPhase::Queued,
          bytes: None,
          total: None,
          message: format!("Waiting for a download slot ({} at a time)", slots.limit()),
        },
      );
      tokio::select! {
        biased;
        () = ctx.cancel.cancelled() => return Err(CANCELLED.to_string()),
        slot = slots.acquire() => slot,
      }
    }
  };
  ctx.cancel.check()?;

  fs::create_dir_all(sdk_root).map_err(|e| format!("mkdir {}: {e}", sdk_root.display()))?;
  let cache_root = paths::sdk_archive_cache_dir();
  fs::create_dir_all(&cache_root)
    .map_err(|e| format!("mkdir archive cache {}: {e}", cache_root.display()))?;
  let cache_key = checksum_cache_key(archive.checksum_type, &archive.checksum)?;
  let legacy_zip = archive_cache_path(&cache_root, archive)?;
  let partial = partial_archive_path(&legacy_zip);

  // One permit per archive: a second install of the same archive waits here
  // and then finds the package installed instead of interleaving writes into
  // the same `.part` file.
  let lock = archive_lock(&cache_key);
  let _permit = tokio::select! {
    biased;
    () = ctx.cancel.cancelled() => return Err(CANCELLED.to_string()),
    permit = lock.acquire_owned() => permit.map_err(|e| format!("archive lock: {e}"))?,
  };
  ctx.cancel.check()?;

  let target = install_target_dir(sdk_root, &package.path);
  if already_installed(&target, package) {
    // A download left from an earlier run is not needed any more.
    cache::forget(&partial);
    cache::forget(&legacy_zip);
    emit(
      app,
      InstallProgress {
        package: package.path.clone(),
        phase: InstallPhase::Done,
        bytes: None,
        total: None,
        message: "Already installed".to_string(),
      },
    );
    return Ok(());
  }

  // An older build kept the finished archive as `<key>.zip`. It is the same
  // bytes, so it becomes this install's download.
  if legacy_zip.is_file() && !partial.exists() {
    fs::rename(&legacy_zip, &partial)
      .map_err(|e| format!("reuse {}: {e}", legacy_zip.display()))?;
  }
  if file_len(&partial) > archive.size {
    cache::forget(&partial);
  }
  cache::remember(&partial, &package.path, archive.size);

  // A complete download is hashed once, here, and not again before unpack.
  let mut verified = false;
  if file_len(&partial) == archive.size {
    emit(
      app,
      InstallProgress {
        package: package.path.clone(),
        phase: InstallPhase::Verify,
        bytes: None,
        total: None,
        message: "Verifying checksum".to_string(),
      },
    );
    verified = verify_download(&partial, archive).await.is_ok();
    if !verified {
      fs::remove_file(&partial)
        .map_err(|e| format!("remove invalid download {}: {e}", partial.display()))?;
      cache::remember(&partial, &package.path, archive.size);
    }
  }

  // Refuse before spending bandwidth on a download that cannot land.
  let parent = extraction_parent(sdk_root, &package.path);
  {
    let probe = parent.clone();
    let remaining = archive.size.saturating_sub(file_len(&partial));
    let size = archive.size;
    tokio::task::spawn_blocking(move || check_free_space(&probe, size, remaining == 0))
      .await
      .map_err(|e| format!("disk check task: {e}"))??;
  }

  if !verified {
    download_archive(app, archive, &package.path, &partial, &ctx.cancel).await?;
    ctx.cancel.check()?;
    emit(
      app,
      InstallProgress {
        package: package.path.clone(),
        phase: InstallPhase::Verify,
        bytes: None,
        total: None,
        message: "Verifying checksum".to_string(),
      },
    );
    if let Err(error) = verify_download(&partial, archive).await {
      cache::forget(&partial);
      return Err(error);
    }
  }
  ctx.cancel.check()?;

  let zip = partial.clone();
  let unpack_target = target.clone();
  let unpack_app = ctx.app.clone();
  let unpack_cancel = ctx.cancel.clone();
  let unpack_package = package.path.clone();
  tokio::task::spawn_blocking(move || {
    unpack::extract_and_swap(&zip, &unpack_target, &unpack_cancel, &mut |done, total| {
      emit(
        unpack_app.as_ref(),
        InstallProgress {
          package: unpack_package.clone(),
          phase: InstallPhase::Extract,
          bytes: Some(done),
          total: Some(total),
          message: "Unpacking".to_string(),
        },
      );
    })
  })
  .await
  .map_err(|e| format!("extract task: {e}"))??;

  // Record what landed, so a later refresh can tell a stale install from a
  // current one.
  if let Err(error) = write_install_metadata(&target, package, ctx.license.as_ref()) {
    log::warn!("{}: {error}", package.path);
  }
  // The archive did its job. Keeping it cost 1.6 GB per image.
  cache::forget(&partial);

  emit(
    app,
    InstallProgress {
      package: package.path.clone(),
      phase: InstallPhase::Done,
      bytes: None,
      total: None,
      message: format!("Installed at {}", target.display()),
    },
  );
  Ok(())
}

pub fn uninstall_package(sdk_root: &Path, package_path: &str) -> Result<(), String> {
  let target = install_target_dir(sdk_root, package_path);
  if !target.exists() {
    return Ok(());
  }
  fs::remove_dir_all(&target).map_err(|e| format!("remove {}: {e}", target.display()))?;
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::io::Write as IoWrite;
  use std::net::TcpListener;
  use std::sync::mpsc;
  use std::thread;
  use tempfile::TempDir;

  fn test_archive(url: String, size: u64) -> Archive {
    Archive {
      url,
      size,
      checksum: "a9993e364706816aba3e25717850c26c9cd0d89d".to_string(),
      checksum_type: ChecksumKind::Sha1,
      host_os: None,
      host_arch: None,
    }
  }

  fn test_package(path: &str) -> Package {
    Package {
      path: path.to_string(),
      display_name: "Test Package".to_string(),
      channel_id: "channel-0".to_string(),
      revision: Revision {
        major: 7,
        minor: 1,
        micro: 2,
      },
      license_id: Some("android-sdk-license".to_string()),
      archives: Vec::new(),
    }
  }

  fn serve_once(response: String) -> (String, mpsc::Receiver<String>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = listener.local_addr().expect("address");
    let (request_tx, request_rx) = mpsc::channel();
    let handle = thread::spawn(move || {
      let (mut stream, _) = listener.accept().expect("accept");
      let mut request = Vec::new();
      let mut buffer = [0u8; 1024];
      loop {
        let read = stream.read(&mut buffer).expect("read request");
        if read == 0 {
          break;
        }
        request.extend_from_slice(&buffer[..read]);
        if request.windows(4).any(|window| window == b"\r\n\r\n") {
          break;
        }
      }
      request_tx
        .send(String::from_utf8_lossy(&request).into_owned())
        .expect("send request");
      stream
        .write_all(response.as_bytes())
        .expect("write response");
    });
    (format!("http://{address}/archive.zip"), request_rx, handle)
  }

  // -- paths ---------------------------------------------------------------

  #[test]
  fn extraction_parent_for_single_segment_paths() {
    let sdk = Path::new("/emufleet/sdk");
    assert_eq!(extraction_parent(sdk, "platform-tools"), sdk);
    assert_eq!(extraction_parent(sdk, "emulator"), sdk);
  }

  #[test]
  fn extraction_parent_for_system_image_packages() {
    let sdk = Path::new("/emufleet/sdk");
    assert_eq!(
      extraction_parent(sdk, "system-images;android-34;google_apis;arm64-v8a"),
      Path::new("/emufleet/sdk/system-images/android-34/google_apis")
    );
  }

  #[test]
  fn install_target_dir_resolves_to_final_location() {
    let sdk = Path::new("/emufleet/sdk");
    assert_eq!(
      install_target_dir(sdk, "system-images;android-34;google_apis;arm64-v8a"),
      Path::new("/emufleet/sdk/system-images/android-34/google_apis/arm64-v8a")
    );
    assert_eq!(
      install_target_dir(sdk, "platform-tools"),
      Path::new("/emufleet/sdk/platform-tools")
    );
  }

  #[test]
  fn install_target_dir_handles_a_dotted_api_level() {
    let sdk = Path::new("/emufleet/sdk");
    assert_eq!(
      install_target_dir(sdk, "system-images;android-36.1;google_apis;arm64-v8a"),
      Path::new("/emufleet/sdk/system-images/android-36.1/google_apis/arm64-v8a")
    );
  }

  // -- checksums -----------------------------------------------------------

  #[test]
  fn verify_checksum_accepts_correct_sha1() {
    let dir = TempDir::new().expect("tempdir");
    let p = dir.path().join("payload");
    fs::write(&p, b"abc").expect("write");
    verify_checksum(
      &p,
      ChecksumKind::Sha1,
      "a9993e364706816aba3e25717850c26c9cd0d89d",
    )
    .expect("sha1 ok");
  }

  #[test]
  fn verify_checksum_accepts_correct_sha256() {
    let dir = TempDir::new().expect("tempdir");
    let p = dir.path().join("payload");
    fs::write(&p, b"abc").expect("write");
    verify_checksum(
      &p,
      ChecksumKind::Sha256,
      "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    )
    .expect("sha256 ok");
  }

  #[test]
  fn verify_checksum_is_case_insensitive() {
    let dir = TempDir::new().expect("tempdir");
    let p = dir.path().join("payload");
    fs::write(&p, b"abc").expect("write");
    verify_checksum(
      &p,
      ChecksumKind::Sha1,
      "A9993E364706816ABA3E25717850C26C9CD0D89D",
    )
    .expect("uppercase ok");
  }

  #[test]
  fn verify_checksum_rejects_wrong_hash() {
    let dir = TempDir::new().expect("tempdir");
    let p = dir.path().join("payload");
    fs::write(&p, b"abc").expect("write");
    let err = verify_checksum(
      &p,
      ChecksumKind::Sha1,
      "0000000000000000000000000000000000000000",
    )
    .expect_err("must error");
    assert!(err.contains("checksum mismatch"), "{err}");
  }

  #[tokio::test]
  async fn verify_checksum_async_matches_the_blocking_version() {
    let dir = TempDir::new().expect("tempdir");
    let p = dir.path().join("payload");
    fs::write(&p, b"abc").expect("write");
    verify_checksum_async(
      &p,
      ChecksumKind::Sha1,
      "a9993e364706816aba3e25717850c26c9cd0d89d",
    )
    .await
    .expect("async sha1 ok");
    assert!(
      verify_checksum_async(&p, ChecksumKind::Sha1, "0".repeat(40).as_str())
        .await
        .is_err()
    );
  }

  #[test]
  fn checksum_addressed_cache_paths_are_stable() {
    let archive = test_archive("https://example.test/archive.zip".to_string(), 3);
    let root = Path::new("/cache");
    let cached = archive_cache_path(root, &archive).expect("cache path");
    assert_eq!(
      cached,
      root.join("sha1-a9993e364706816aba3e25717850c26c9cd0d89d.zip")
    );
    assert_eq!(
      partial_archive_path(&cached),
      root.join("sha1-a9993e364706816aba3e25717850c26c9cd0d89d.zip.part")
    );
  }

  #[test]
  fn checksum_cache_key_rejects_path_content() {
    let err = checksum_cache_key(ChecksumKind::Sha1, "../../archive")
      .expect_err("invalid checksum must fail");
    assert!(err.contains("invalid archive checksum"), "{err}");
  }

  fn archive_with_checksum(seed: u8, size: u64) -> Archive {
    Archive {
      checksum: format!("{seed:02x}").repeat(20),
      ..test_archive("http://127.0.0.1:1/archive.zip".to_string(), size)
    }
  }

  #[tokio::test]
  async fn a_download_of_the_wrong_size_is_refused_before_hashing() {
    let dir = TempDir::new().expect("tempdir");
    let partial = dir.path().join("archive.zip.part");
    fs::write(&partial, b"ab").expect("partial");
    let error = verify_download(&partial, &test_archive(String::new(), 3))
      .await
      .expect_err("short");
    assert!(error.contains("download is 2 B"), "{error}");
    fs::write(&partial, b"abc").expect("partial");
    verify_download(&partial, &test_archive(String::new(), 3))
      .await
      .expect("the sha1 of abc");
  }

  #[test]
  fn a_package_at_the_same_revision_is_already_installed() {
    let dir = TempDir::new().expect("tempdir");
    let package = test_package("emulator");
    let target = dir.path().join("emulator");
    assert!(!already_installed(&target, &package));
    fs::create_dir_all(&target).expect("mkdir");
    write_install_metadata(&target, &package, None).expect("metadata");
    assert!(already_installed(&target, &package));
    let newer = Package {
      revision: Revision {
        major: 8,
        minor: 0,
        micro: 0,
      },
      ..package
    };
    assert!(!already_installed(&target, &newer));
  }

  #[test]
  fn an_image_without_its_system_img_is_not_installed() {
    let dir = TempDir::new().expect("tempdir");
    let package = test_package("system-images;android-36;google_apis;arm64-v8a");
    let target = dir.path().join("image");
    fs::create_dir_all(&target).expect("mkdir");
    write_install_metadata(&target, &package, None).expect("metadata");
    assert!(!already_installed(&target, &package));
    fs::write(target.join("system.img"), b"img").expect("write");
    assert!(already_installed(&target, &package));
  }

  async fn stop_with(seed: u8, pause: bool) -> (Result<(), String>, PathBuf) {
    let dir = TempDir::new().expect("tempdir");
    let archive = archive_with_checksum(seed, 10);
    let partial = partial_path_for(&archive).expect("partial path");
    fs::write(&partial, b"abc").expect("partial");
    let path = format!("stop-test-{seed}");
    let token = begin_install(&path);
    if pause {
      assert!(pause_install(&path));
    } else {
      assert!(cancel_install(&path));
    }
    let ctx = InstallContext {
      app: None,
      cancel: token,
      license: None,
    };
    let result = install_package_with(dir.path(), &test_package(&path), &archive, &ctx).await;
    end_install(&path);
    (result, partial)
  }

  #[tokio::test]
  async fn a_pause_keeps_the_partial_download() {
    let (result, partial) = stop_with(0xa1, true).await;
    assert_eq!(result.expect_err("paused"), PAUSED);
    assert!(partial.exists(), "Resume continues from these bytes");
    cache::forget(&partial);
  }

  #[tokio::test]
  async fn a_cancel_drops_the_partial_download() {
    let (result, partial) = stop_with(0xa2, false).await;
    assert!(is_cancellation(&result.expect_err("cancelled")));
    assert!(!partial.exists(), "a cancel leaves nothing in the cache");
  }

  #[test]
  fn pause_of_nothing_running_is_false() {
    assert!(!pause_install("nothing-runs-here"));
    assert!(!is_paused("nothing-runs-here"));
  }

  // -- download ------------------------------------------------------------

  #[tokio::test]
  async fn partial_download_resumes_with_range_request() {
    let response = "HTTP/1.1 206 Partial Content\r\nContent-Length: 3\r\nContent-Range: bytes 3-5/6\r\nConnection: close\r\n\r\ndef";
    let (url, request_rx, server) = serve_once(response.to_string());
    let archive = test_archive(url, 6);
    let dir = TempDir::new().expect("tempdir");
    let partial = dir.path().join("archive.zip.part");
    fs::write(&partial, b"abc").expect("partial");

    download_archive(
      None,
      &archive,
      "test-package",
      &partial,
      &CancellationToken::new(),
    )
    .await
    .expect("resume");

    let request = request_rx.recv().expect("request");
    server.join().expect("server");
    assert!(request.contains("range: bytes=3-") || request.contains("Range: bytes=3-"));
    assert_eq!(fs::read(&partial).expect("payload"), b"abcdef");
  }

  #[tokio::test]
  async fn ignored_range_replaces_partial_content() {
    let response = "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nabcdef";
    let (url, request_rx, server) = serve_once(response.to_string());
    let archive = test_archive(url, 6);
    let dir = TempDir::new().expect("tempdir");
    let partial = dir.path().join("archive.zip.part");
    fs::write(&partial, b"stale").expect("partial");

    download_archive(
      None,
      &archive,
      "test-package",
      &partial,
      &CancellationToken::new(),
    )
    .await
    .expect("restart");

    let request = request_rx.recv().expect("request");
    server.join().expect("server");
    assert!(request.contains("range: bytes=5-") || request.contains("Range: bytes=5-"));
    assert_eq!(fs::read(&partial).expect("payload"), b"abcdef");
  }

  #[tokio::test]
  async fn a_404_is_not_retried() {
    // One-shot server: a retry would hang waiting for a second accept, so
    // completing at all proves the permanent status short-circuited.
    let response = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    let (url, _rx, server) = serve_once(response.to_string());
    let archive = test_archive(url, 6);
    let dir = TempDir::new().expect("tempdir");
    let partial = dir.path().join("archive.zip.part");

    let error = download_archive(
      None,
      &archive,
      "test-package",
      &partial,
      &CancellationToken::new(),
    )
    .await
    .expect_err("404 must fail");
    server.join().expect("server");
    assert!(error.contains("404"), "{error}");
    assert!(
      !error.contains("attempts"),
      "must not have retried: {error}"
    );
  }

  #[tokio::test]
  async fn a_cancelled_download_stops_before_contacting_the_server() {
    let archive = test_archive("http://127.0.0.1:1/archive.zip".to_string(), 6);
    let dir = TempDir::new().expect("tempdir");
    let cancel = CancellationToken::new();
    cancel.cancel();
    let ctx = InstallContext {
      app: None,
      cancel,
      license: None,
    };
    let error = install_package_with(dir.path(), &test_package("platform-tools"), &archive, &ctx)
      .await
      .expect_err("cancelled");
    assert!(is_cancellation(&error), "{error}");
    // Nothing was written: a cancelled install leaves no half-made target.
    assert!(!dir.path().join("platform-tools").exists());
  }

  #[test]
  fn cancellation_is_distinguishable_from_a_real_failure() {
    assert!(is_cancellation(CANCELLED));
    assert!(!is_cancellation("checksum mismatch: expected a, got b"));
    assert!(!is_cancellation(""));
  }

  #[test]
  fn the_cancelled_phase_serialises_for_the_ui() {
    let payload = InstallProgress {
      package: "platform-tools".to_string(),
      phase: InstallPhase::Cancelled,
      bytes: None,
      total: None,
      message: "Install cancelled".to_string(),
    };
    let json = serde_json::to_string(&payload).expect("json");
    assert!(json.contains("\"phase\":\"cancelled\""), "{json}");
  }

  // -- cancellation --------------------------------------------------------

  #[test]
  fn cancellation_token_reports_its_state() {
    let token = CancellationToken::new();
    assert!(!token.is_cancelled());
    token.cancel();
    assert!(token.is_cancelled());
    // Idempotent.
    token.cancel();
    assert!(token.is_cancelled());
  }

  #[test]
  fn cancellation_token_clones_share_state() {
    let token = CancellationToken::new();
    let clone = token.clone();
    clone.cancel();
    assert!(token.is_cancelled());
  }

  #[tokio::test]
  async fn cancelled_future_resolves_after_cancel() {
    let token = CancellationToken::new();
    let waiter = token.clone();
    let handle = tokio::spawn(async move { waiter.cancelled().await });
    tokio::task::yield_now().await;
    token.cancel();
    tokio::time::timeout(Duration::from_secs(5), handle)
      .await
      .expect("must resolve")
      .expect("join");
  }

  #[tokio::test]
  async fn cancelled_future_resolves_immediately_when_already_cancelled() {
    let token = CancellationToken::new();
    token.cancel();
    tokio::time::timeout(Duration::from_secs(5), token.cancelled())
      .await
      .expect("must resolve immediately");
  }

  #[test]
  fn registry_tracks_and_cancels_an_install() {
    let path = "system-images;android-99;registry-test;x86_64";
    assert!(!cancel_install(path), "nothing registered yet");
    let token = begin_install(path);
    assert!(installs_in_flight().iter().any(|p| p == path));
    assert!(cancel_install(path));
    assert!(token.is_cancelled());
    end_install(path);
    assert!(!installs_in_flight().iter().any(|p| p == path));
    assert!(!cancel_install(path));
  }

  #[test]
  fn archive_locks_are_shared_per_checksum() {
    let a = archive_lock("sha1-aaaa");
    let b = archive_lock("sha1-aaaa");
    let c = archive_lock("sha1-bbbb");
    assert!(Arc::ptr_eq(&a, &b), "same checksum must share a permit");
    assert!(!Arc::ptr_eq(&a, &c), "different checksums are independent");
  }

  #[test]
  fn the_two_new_phases_are_on_the_wire_as_the_ui_expects() {
    // The front end switches on these exact strings.
    assert_eq!(
      serde_json::to_string(&InstallPhase::Queued).expect("serialize"),
      "\"queued\""
    );
    assert_eq!(
      serde_json::to_string(&InstallPhase::Failed).expect("serialize"),
      "\"failed\""
    );
  }

  #[tokio::test]
  async fn one_archive_is_downloaded_once_under_concurrency() {
    // Holding the permit blocks a second acquirer for the same checksum.
    let lock = archive_lock("sha1-concurrency-probe");
    let held = lock.clone().acquire_owned().await.expect("first permit");
    let second = lock.clone().try_acquire_owned();
    assert!(second.is_err(), "a second concurrent fetch must wait");
    drop(held);
    assert!(
      lock.try_acquire_owned().is_ok(),
      "the permit must be released"
    );
  }

  // -- free space ----------------------------------------------------------

  #[test]
  fn extracted_size_estimate_matches_the_observed_ratio() {
    // A 1.61 GB system image expands past 4.2 GB.
    let archive = 1_610_393_229u64;
    let expanded = estimated_extracted_bytes(archive);
    assert!(expanded > 4_000_000_000, "{expanded}");
    assert!(expanded < 4_500_000_000, "{expanded}");
  }

  #[test]
  fn required_space_includes_the_archive_only_when_it_must_be_downloaded() {
    let archive = 1_000_000_000u64;
    let cached = required_free_bytes(archive, true);
    let fresh = required_free_bytes(archive, false);
    assert_eq!(fresh - cached, archive);
    // 2.6x expansion with the emulator's own 1.2x safety factor.
    assert_eq!(cached, 3_120_000_000);
  }

  #[test]
  fn required_space_saturates_instead_of_overflowing() {
    let huge = required_free_bytes(u64::MAX, false);
    assert!(huge > 0, "must not wrap to zero");
  }

  #[test]
  fn zero_sized_archive_needs_nothing() {
    assert_eq!(required_free_bytes(0, true), 0);
  }

  #[test]
  fn df_output_is_parsed_from_the_available_column() {
    let output = "Filesystem   1024-blocks       Used  Available Capacity  Mounted on\n\
                  /dev/disk6s1  4000581936 1939790144 2060309264    49%    /Volumes/Media\n";
    assert_eq!(parse_df_available_kb(output), Some(2_060_309_264));
  }

  #[test]
  fn df_output_with_a_wrapped_device_name_uses_the_last_record() {
    // `df -P` promises one line per filesystem, but be tolerant anyway.
    let output = "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
                  /dev/mapper/a 100 40 60 40% /\n";
    assert_eq!(parse_df_available_kb(output), Some(60));
  }

  #[test]
  fn df_parsing_rejects_junk() {
    assert_eq!(parse_df_available_kb(""), None);
    assert_eq!(parse_df_available_kb("header only\n"), None);
    assert_eq!(parse_df_available_kb("h\nnot enough fields\n"), None);
  }

  #[test]
  fn powershell_free_output_is_parsed() {
    assert_eq!(
      parse_powershell_free("\r\n123456789\r\n"),
      Some(123_456_789)
    );
    assert_eq!(parse_powershell_free(""), None);
    assert_eq!(parse_powershell_free("Get-PSDrive : error"), None);
  }

  #[test]
  fn free_space_probe_walks_up_to_an_existing_ancestor() {
    let dir = TempDir::new().expect("tempdir");
    let deep = dir.path().join("a/b/c/does-not-exist");
    // Must not panic, and must resolve to the same filesystem as the nearest
    // existing ancestor. The exact figure moves between the two probes on a
    // live machine, so compare magnitude rather than equality.
    match (free_space_bytes(&deep), free_space_bytes(dir.path())) {
      (Some(deep_free), Some(parent_free)) => {
        let delta = deep_free.abs_diff(parent_free);
        assert!(
          delta < parent_free / 100 + 1_048_576,
          "probes landed on different filesystems: {deep_free} vs {parent_free}"
        );
      }
      (None, None) => {}
      (a, b) => panic!("probe disagreed about availability: {a:?} vs {b:?}"),
    }
  }

  #[test]
  fn a_tiny_archive_always_fits() {
    let dir = TempDir::new().expect("tempdir");
    check_free_space(dir.path(), 1024, true).expect("1 KB must fit");
  }

  #[test]
  fn an_impossible_archive_is_refused_when_free_space_is_known() {
    let dir = TempDir::new().expect("tempdir");
    if free_space_bytes(dir.path()).is_none() {
      return; // Cannot probe here; the check is documented to pass.
    }
    let error = check_free_space(dir.path(), u64::MAX / 8, true).expect_err("must refuse");
    assert!(error.contains("not enough disk space"), "{error}");
  }

  #[test]
  fn byte_formatting_is_readable() {
    assert_eq!(format_bytes(0), "0 B");
    assert_eq!(format_bytes(512), "512 B");
    assert_eq!(format_bytes(1024), "1.0 KB");
    assert_eq!(format_bytes(1_610_393_229), "1.5 GB");
  }

  // -- installed metadata --------------------------------------------------

  #[test]
  fn source_properties_parse_matches_a_real_file() {
    let real = "Pkg.Desc=System Image arm64-v8a with Google Play.\n\
                Pkg.Revision=3\n\
                Pkg.Dependencies=emulator#35.4.9\n\
                AndroidVersion.ApiLevel=36.1\n\
                AndroidVersion.ExtensionLevel=20\n\
                SystemImage.Abi=arm64-v8a\n\
                SystemImage.TagId=google_apis_playstore\n";
    let props = parse_source_properties(real);
    assert_eq!(props.get("Pkg.Revision").map(String::as_str), Some("3"));
    assert_eq!(
      props.get("AndroidVersion.ApiLevel").map(String::as_str),
      Some("36.1")
    );
    let meta = metadata_from_properties(&props);
    assert_eq!(
      meta.revision,
      Some(Revision {
        major: 3,
        minor: 0,
        micro: 0
      })
    );
    // Proof that a dotted level survives the round trip an integer parse lost.
    assert_eq!(meta.api_level.expect("api").to_string(), "36.1");
    assert_eq!(meta.abi.as_deref(), Some("arm64-v8a"));
    assert_eq!(meta.tag_id.as_deref(), Some("google_apis_playstore"));
  }

  #[test]
  fn source_properties_parse_skips_comments_and_blanks() {
    let props = parse_source_properties("# comment\n\n! also comment\nPkg.Revision=1\nbroken\n");
    assert_eq!(props.len(), 1);
    assert_eq!(props.get("Pkg.Revision").map(String::as_str), Some("1"));
  }

  #[test]
  fn rendered_source_properties_round_trip() {
    let pkg = test_package("system-images;android-36.1;google_apis;arm64-v8a");
    let rendered = render_source_properties(&pkg);
    let props = parse_source_properties(&rendered);
    assert_eq!(props.get("Pkg.Revision").map(String::as_str), Some("7.1.2"));
    assert_eq!(
      props.get("AndroidVersion.ApiLevel").map(String::as_str),
      Some("36.1")
    );
    assert_eq!(
      props.get("SystemImage.TagId").map(String::as_str),
      Some("google_apis")
    );
    assert_eq!(
      props.get("SystemImage.Abi").map(String::as_str),
      Some("arm64-v8a")
    );
    let meta = metadata_from_properties(&props);
    assert_eq!(meta.revision, Some(pkg.revision));
    // A dotted level carries no extension, so the key is absent.
    assert!(!props.contains_key("AndroidVersion.ExtensionLevel"));
  }

  #[test]
  fn rendered_source_properties_record_an_extension_level() {
    let props = parse_source_properties(&render_source_properties(&test_package(
      "system-images;android-35-ext15;google_apis;x86_64",
    )));
    assert_eq!(
      props.get("AndroidVersion.ApiLevel").map(String::as_str),
      Some("35-ext15")
    );
    assert_eq!(
      props
        .get("AndroidVersion.ExtensionLevel")
        .map(String::as_str),
      Some("15")
    );
  }

  #[test]
  fn rendered_source_properties_omit_image_fields_for_a_tool() {
    let props = parse_source_properties(&render_source_properties(&test_package("platform-tools")));
    assert!(!props.contains_key("SystemImage.Abi"));
    assert!(!props.contains_key("AndroidVersion.ApiLevel"));
    assert_eq!(
      props.get("Pkg.Path").map(String::as_str),
      Some("platform-tools")
    );
    assert_eq!(props.get("Pkg.UserSrc").map(String::as_str), Some("false"));
  }

  #[test]
  fn metadata_is_written_and_read_back() {
    let dir = TempDir::new().expect("tempdir");
    let pkg = test_package("system-images;android-35-ext15;google_apis;x86_64");
    write_install_metadata(dir.path(), &pkg, None).expect("write");

    let meta = read_installed_metadata(dir.path()).expect("read");
    assert_eq!(meta.revision, Some(pkg.revision));
    assert_eq!(meta.api_level.expect("api").to_string(), "35-ext15");
    assert!(dir.path().join(PACKAGE_XML).exists());
  }

  #[test]
  fn reading_metadata_from_a_bare_directory_returns_none() {
    let dir = TempDir::new().expect("tempdir");
    assert!(read_installed_metadata(dir.path()).is_none());
  }

  #[test]
  fn package_xml_round_trips_through_the_manifest_parser() {
    let pkg = test_package("system-images;android-36.1;google_apis;arm64-v8a");
    let license = License {
      id: "android-sdk-license".to_string(),
      license_type: "text".to_string(),
      // Characters that must survive escaping.
      text: "Terms & <conditions>\n".to_string(),
    };
    let xml = render_package_xml(&pkg, Some(&license));
    let parsed = crate::sdk::repository::parse_manifest(&xml, "https://example.test/package.xml")
      .expect("re-parse our own output");
    assert_eq!(parsed.packages.len(), 1);
    assert_eq!(parsed.packages[0].path, pkg.path);
    assert_eq!(parsed.packages[0].revision, pkg.revision);
    assert_eq!(
      parsed.packages[0].license_id.as_deref(),
      Some("android-sdk-license")
    );
    assert_eq!(parsed.licenses.len(), 1);
    assert_eq!(
      parsed.licenses[0].text, license.text,
      "escaping must be lossless"
    );
  }

  #[test]
  fn package_xml_for_a_tool_uses_the_generic_details_type() {
    let xml = render_package_xml(&test_package("platform-tools"), None);
    assert!(xml.contains("genericDetailsType"), "{xml}");
    assert!(!xml.contains("sysImgDetailsType"));
    assert!(!xml.contains("<license"));
  }

  #[test]
  fn package_xml_for_an_image_carries_the_image_details() {
    let xml = render_package_xml(
      &test_package("system-images;android-34;google_apis;arm64-v8a"),
      None,
    );
    assert!(xml.contains("sysImgDetailsType"), "{xml}");
    assert!(xml.contains("<api-level>34</api-level>"), "{xml}");
    assert!(xml.contains("<abi>arm64-v8a</abi>"), "{xml}");
    assert!(xml.contains("<id>google_apis</id>"), "{xml}");
  }

  #[test]
  fn system_image_parts_rejects_non_image_paths() {
    assert!(system_image_parts("platform-tools").is_none());
    assert!(system_image_parts("system-images;android-34;tag").is_none());
    assert!(system_image_parts("system-images;v34;tag;abi").is_none());
    let (api, tag, abi) =
      system_image_parts("system-images;android-CANARY;google_apis;x86_64").expect("parts");
    assert_eq!(api.to_string(), "CANARY");
    assert_eq!(tag, "google_apis");
    assert_eq!(abi, "x86_64");
  }

  // -- uninstall -----------------------------------------------------------

  #[test]
  fn uninstall_package_removes_install_dir() {
    let dir = TempDir::new().expect("tempdir");
    let sdk = dir.path();
    let target = install_target_dir(sdk, "system-images;android-34;google_apis;arm64-v8a");
    fs::create_dir_all(&target).expect("mkdir");
    fs::write(target.join("system.img"), b"stub").expect("write");
    assert!(target.exists());

    uninstall_package(sdk, "system-images;android-34;google_apis;arm64-v8a").expect("ok");
    assert!(!target.exists());
  }

  #[test]
  fn uninstall_package_is_idempotent() {
    let dir = TempDir::new().expect("tempdir");
    uninstall_package(dir.path(), "system-images;android-99;default;x86_64").expect("ok");
  }

  // -- content range -------------------------------------------------------

  #[test]
  fn parse_total_from_content_range_extracts_total() {
    assert_eq!(
      parse_total_from_content_range("bytes 100-999/1000"),
      Some(1000)
    );
    assert_eq!(parse_total_from_content_range("bytes 0-0/1"), Some(1));
  }

  #[test]
  fn parse_total_from_content_range_handles_unknown_total() {
    assert_eq!(parse_total_from_content_range("bytes 100-999/*"), None);
  }

  #[test]
  fn parse_total_from_content_range_rejects_malformed_values() {
    assert_eq!(parse_total_from_content_range("nonsense"), None);
    assert_eq!(parse_total_from_content_range("bytes 0-0"), None);
    assert_eq!(parse_total_from_content_range("bytes 0-0/abc"), None);
  }
}
