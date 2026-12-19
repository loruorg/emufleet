//! Moving files between the host and a guest: `push`, `pull`, and a one-way
//! host→guest folder sync that skips what has not changed.
//!
//! `push` and `pull` themselves already live in [`crate::adb::transfer`] and
//! are reused. What is here is everything the sync needs: reading the guest's
//! side of the tree, comparing it with the host's, and the two ways `/sdcard`
//! behaves unlike a normal filesystem.
//!
//! # `/sdcard` is not `/data`, and the difference can lose a file
//!
//! Captured on this machine against `emulator-5554`:
//!
//! ```text
//! $ mount | grep storage/emulated
//! /dev/fuse on /storage/emulated type fuse (rw,lazytime,nosuid,nodev,noexec,noatime,…)
//! $ ls -ld /sdcard
//! lrw-r--r-- … /sdcard -> /storage/self/primary
//! ```
//!
//! **Case.** `/sdcard` is case-insensitive and case-preserving; `/data` is
//! case-sensitive:
//!
//! ```text
//! /sdcard:            /data/local/tmp:
//!   mkdir EmuFleetCase                mkdir EFCase
//!   echo hi > …/File.txt              echo A > …/File.txt
//!   cat …/emufleetcase/file.txt → hi  cat …/efcase/file.txt → No such file or directory
//!   echo LOWER > file.txt             echo B > file.txt
//!   ls → File.txt  (one file)         ls → File.txt, file.txt  (two files)
//! ```
//!
//! So a host directory holding both `Readme.md` and `README.md` collapses into
//! one file on `/sdcard`, and the second push silently overwrites the first.
//! [`case_collisions`] finds that in the plan and [`plan_sync`] marks it, so the
//! sync can refuse instead of quietly losing data.
//!
//! **Permissions.** `chmod` under `/sdcard` exits 0 and changes nothing, and
//! the mount is `noexec`:
//!
//! ```text
//! /sdcard:                                  /data/local/tmp:
//!   chmod 700 …/File.txt → exit 0             chmod 700 …/File.txt → exit 0
//!   ls -l   → -rw-rw---- (unchanged)          ls -l   → -rwx------ (applied)
//!   chmod +x → still -rw-rw----
//! ```
//!
//! A pushed script therefore cannot be made executable on `/sdcard` at all.
//! [`storage_note`] says so rather than leaving the user to discover it.
//!
//! # Why size and mtime are enough
//!
//! `adb push` preserves the host's mtime to the second, and creates missing
//! parent directories. Both captured:
//!
//! ```text
//! host:  10 1787967262 …/synctest/one.txt
//! $ adb push …/one.txt /sdcard/EmuFleetSync/deep/one.txt   # deep/ did not exist
//! guest: 10 1787967262 /sdcard/EmuFleetSync/deep/one.txt
//! ```
//!
//! That is what makes size+mtime a trustworthy skip test and the default here.
//! [`SyncCompare::Checksum`] exists for the case where it is not enough (a file
//! rewritten with the same length inside the same second), and costs a
//! `sha256sum` per candidate on the device.
//!
//! # Reading the guest side
//!
//! ```text
//! $ find /sdcard/EFEmpty -type f -exec stat -c '%s %Y %n' {} +
//! 2 1787968196 /sdcard/EFEmpty/a b/c d.txt        ← spaces in the path are fine
//! $ find /sdcard/EFEmpty -type f …                 # empty directory
//! (no output, exit 0)
//! $ find /sdcard/NoSuchDirXyz -type f …
//! find: '/sdcard/NoSuchDirXyz': No such file or directory
//! exit=1                                           ← "nothing there yet", not an error
//! ```
//!
//! The size and the mtime never contain a space and the path is last, so
//! [`parse_stat_lines`] splits twice and takes the rest — which is why a guest
//! file called `c d.txt` survives.

use super::AppsError;
use crate::adb::serial::Serial;
use crate::adb::shell::{self, Quoting};
use crate::adb::transfer::validate_remote_path;
use crate::adb::{Adb, SHELL_TIMEOUT};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// How many files a single sync will look at. A shared folder is a working
/// directory, not a disk image; past this the user has almost certainly pointed
/// at the wrong place, and the honest answer is to say so rather than to spend
/// ten minutes hashing their home directory.
pub const MAX_SYNC_FILES: usize = 20_000;

/// How deep the host walk goes. Guards against a symlink loop that
/// `std::fs::read_dir` would otherwise follow forever.
pub const MAX_SYNC_DEPTH: usize = 32;

// ---------------------------------------------------------------------------
// Guest paths
// ---------------------------------------------------------------------------

/// Prefixes served by the FUSE storage daemon, which is case-insensitive and
/// ignores `chmod`.
///
/// `/sdcard` is a symlink to `/storage/self/primary`, and the emulated volume
/// is also reachable as `/storage/emulated/<user>` and `/mnt/user/<user>/…`,
/// all captured from `mount` and `ls -ld` on this device.
const FUSE_STORAGE_PREFIXES: &[&str] = &[
  "/sdcard",
  "/storage/emulated",
  "/storage/self/primary",
  "/mnt/user",
  "/mnt/runtime",
  "/mnt/androidwritable",
  "/mnt/installer",
];

/// True when a guest path lands on the FUSE storage volume. Pure.
pub fn is_fuse_storage_path(path: &str) -> bool {
  let path = path.trim_end_matches('/');
  FUSE_STORAGE_PREFIXES
    .iter()
    .any(|prefix| path == *prefix || path.starts_with(&format!("{prefix}/")))
}

/// What the user should know about the destination before they trust it.
///
/// `None` for an ordinary path. This is not decoration: without it, a user who
/// pushes a shell script to `/sdcard` and cannot run it has no way to find out
/// why, because every command involved exits 0.
pub fn storage_note(path: &str) -> Option<String> {
  is_fuse_storage_path(path).then(|| {
    "This is the emulated storage volume. It is case-insensitive, so two files whose names differ \
     only in case become one; chmod is accepted and then ignored; and the mount is noexec, so \
     nothing pushed here can be run."
      .to_string()
  })
}

/// Reject a guest directory that is not usable as a sync destination.
///
/// Stricter than [`crate::adb::transfer::validate_remote_path`], which is about
/// a single file: a sync destination must be absolute and must not contain
/// `..`, because every remote path in the plan is built by joining onto it and
/// a `..` would let the plan escape the directory the user chose — including
/// the `remove` list.
pub fn validate_guest_dir(path: &str) -> Result<String, AppsError> {
  validate_remote_path(path)?;
  let trimmed = path.trim();
  if !trimmed.starts_with('/') {
    return Err(AppsError::Rejected(format!(
      "{trimmed:?} is not an absolute path on the device. Use something like /sdcard/Download."
    )));
  }
  if trimmed.split('/').any(|segment| segment == "..") {
    return Err(AppsError::Rejected(format!(
      "{trimmed:?} contains '..', which could place files outside the folder you chose."
    )));
  }
  if trimmed == "/" {
    return Err(AppsError::Rejected(
      "The device's root directory is not a sync destination.".to_string(),
    ));
  }
  Ok(trimmed.trim_end_matches('/').to_string())
}

/// Join a guest directory and a relative path, POSIX style. Pure.
///
/// Host separators are normalised, because a relative path computed on Windows
/// arrives as `sub\file.txt` and the device would treat the backslash as part
/// of the filename.
pub fn guest_join(dir: &str, relative: &str) -> String {
  let dir = dir.trim_end_matches('/');
  let relative = relative.replace('\\', "/");
  let relative = relative.trim_start_matches('/');
  format!("{dir}/{relative}")
}

/// The relative path of `full` under `base`, POSIX style. Pure.
pub fn guest_relative(base: &str, full: &str) -> Option<String> {
  let base = base.trim_end_matches('/');
  let rest = full.strip_prefix(base)?;
  let rest = rest.strip_prefix('/')?;
  (!rest.is_empty()).then(|| rest.to_string())
}

// ---------------------------------------------------------------------------
// Both sides of the tree
// ---------------------------------------------------------------------------

/// One file on the host, as the sync sees it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HostFile {
  /// Path relative to the sync root, with `/` separators.
  pub rel: String,
  /// The absolute host path, which is what `adb push` is given.
  pub absolute: String,
  pub size: u64,
  /// Seconds since the epoch. The guest stores whole seconds
  /// (`stat -c %Y`), so there is no point keeping more precision than that.
  pub mtime_secs: i64,
}

/// One file on the guest.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RemoteFile {
  pub rel: String,
  pub path: String,
  pub size: u64,
  pub mtime_secs: i64,
}

/// The device-side argv that lists a tree with sizes and mtimes.
///
/// `-exec … {} +` batches the paths into as few `stat` calls as the argument
/// limit allows, which matters: `-exec … {} \;` forks once per file and turns a
/// two-thousand-file listing into two thousand processes.
pub fn find_stat_args(dir: &str) -> Vec<String> {
  vec![
    "find".to_string(),
    dir.to_string(),
    "-type".to_string(),
    "f".to_string(),
    "-exec".to_string(),
    "stat".to_string(),
    "-c".to_string(),
    "%s %Y %n".to_string(),
    "{}".to_string(),
    "+".to_string(),
  ]
}

/// Parse `stat -c '%s %Y %n'` output into guest files under `base`.
///
/// Splits at most twice, so a path containing spaces survives — verified
/// against `2 1787968196 /sdcard/EFEmpty/a b/c d.txt`. A line that is not three
/// fields (`find:`'s own error, for instance) is skipped rather than turned
/// into a file with a nonsense size.
pub fn parse_stat_lines(text: &str, base: &str) -> Vec<RemoteFile> {
  let mut files = Vec::new();
  for raw in text.lines() {
    let line = raw.trim_end_matches(['\r', '\n']);
    if line.trim().is_empty() {
      continue;
    }
    let mut parts = line.splitn(3, ' ');
    let (Some(size), Some(mtime), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
      continue;
    };
    let (Ok(size), Ok(mtime_secs)) = (size.parse::<u64>(), mtime.parse::<i64>()) else {
      continue;
    };
    let Some(rel) = guest_relative(base, path) else {
      continue;
    };
    files.push(RemoteFile {
      rel,
      path: path.to_string(),
      size,
      mtime_secs,
    });
  }
  files.sort_by(|a, b| a.rel.cmp(&b.rel));
  files
}

/// Parse `sha256sum` output: `<64 hex>  <path>` (two spaces).
pub fn parse_sha256sums(text: &str, base: &str) -> BTreeMap<String, String> {
  let mut map = BTreeMap::new();
  for line in text.lines() {
    let line = line.trim_end_matches(['\r', '\n']);
    let Some((digest, path)) = line.split_once("  ") else {
      continue;
    };
    let digest = digest.trim();
    if digest.len() != 64 || !digest.chars().all(|c| c.is_ascii_hexdigit()) {
      continue;
    }
    if let Some(rel) = guest_relative(base, path.trim()) {
      map.insert(rel, digest.to_ascii_lowercase());
    }
  }
  map
}

/// Walk a host directory into the sync's view of it.
///
/// Symlinks are followed for files but never descended into as directories, and
/// the walk is depth-bounded, so a link pointing at an ancestor cannot make
/// this run forever.
pub fn walk_host_dir(root: &Path) -> Result<Vec<HostFile>, AppsError> {
  if !root.is_dir() {
    return Err(AppsError::Io(format!(
      "{} is not a folder, so there is nothing to sync from.",
      root.display()
    )));
  }
  let mut files = Vec::new();
  let mut queue: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
  while let Some((dir, depth)) = queue.pop() {
    if depth > MAX_SYNC_DEPTH {
      return Err(AppsError::Io(format!(
        "{} nests more than {MAX_SYNC_DEPTH} levels deep. That is usually a symlink loop; nothing \
         was synced.",
        root.display()
      )));
    }
    let entries = std::fs::read_dir(&dir)
      .map_err(|e| AppsError::Io(format!("Cannot read {}: {e}", dir.display())))?;
    for entry in entries {
      let entry =
        entry.map_err(|e| AppsError::Io(format!("Cannot read {}: {e}", dir.display())))?;
      let path = entry.path();
      // `metadata` follows symlinks; `file_type` does not. A symlinked file is
      // pushed as its target's contents, which is what a user expects; a
      // symlinked directory is skipped, which is what stops the loop.
      let file_type = entry
        .file_type()
        .map_err(|e| AppsError::Io(format!("Cannot read {}: {e}", path.display())))?;
      if file_type.is_symlink() && path.is_dir() {
        continue;
      }
      if path.is_dir() {
        queue.push((path, depth + 1));
        continue;
      }
      let metadata = match std::fs::metadata(&path) {
        Ok(metadata) => metadata,
        // A broken symlink or a file removed mid-walk is not a reason to fail
        // the whole sync.
        Err(_) => continue,
      };
      if !metadata.is_file() {
        continue;
      }
      let Some(rel) = relative_key(root, &path) else {
        continue;
      };
      files.push(HostFile {
        rel,
        absolute: path.to_string_lossy().into_owned(),
        size: metadata.len(),
        mtime_secs: mtime_secs(&metadata),
      });
      if files.len() > MAX_SYNC_FILES {
        return Err(AppsError::Io(format!(
          "{} holds more than {MAX_SYNC_FILES} files. Point the sync at a smaller folder.",
          root.display()
        )));
      }
    }
  }
  files.sort_by(|a, b| a.rel.cmp(&b.rel));
  Ok(files)
}

/// A path relative to `root`, with `/` separators. Pure.
pub fn relative_key(root: &Path, path: &Path) -> Option<String> {
  let rel = path.strip_prefix(root).ok()?;
  let text = rel
    .components()
    .map(|c| c.as_os_str().to_string_lossy().into_owned())
    .collect::<Vec<_>>()
    .join("/");
  (!text.is_empty()).then_some(text)
}

/// Seconds since the epoch, or 0 when the platform will not say.
fn mtime_secs(metadata: &std::fs::Metadata) -> i64 {
  metadata
    .modified()
    .ok()
    .and_then(|time| {
      time
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs() as i64)
    })
    .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// The plan — pure
// ---------------------------------------------------------------------------

/// How a host file and a guest file are judged the same.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncCompare {
  /// Same length is enough. Fastest, and wrong whenever a file is edited
  /// without changing its length.
  SizeOnly,
  /// Same length and same mtime. The default, and trustworthy because
  /// `adb push` preserves the host mtime exactly — measured.
  #[default]
  SizeAndTime,
  /// Same SHA-256. Costs a `sha256sum` on the device and a read on the host
  /// for every file that is not already ruled out by size.
  Checksum,
}

/// What a sync should do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SyncOptions {
  pub compare: SyncCompare,
  /// Remove guest files under the destination that the host no longer has.
  /// Off by default: a shared folder often holds things the app wrote.
  pub delete_extraneous: bool,
  /// Go ahead even when two host names differ only in case and the destination
  /// is case-insensitive. Off by default, because the result is silent data
  /// loss.
  pub allow_case_collisions: bool,
  /// Set by the caller from [`is_fuse_storage_path`].
  pub target_is_case_insensitive: bool,
}

/// Digests for [`SyncCompare::Checksum`], keyed by relative path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncDigests {
  pub host: BTreeMap<String, String>,
  pub remote: BTreeMap<String, String>,
}

/// Why a file is being uploaded.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UploadReason {
  /// The guest does not have it.
  New,
  /// Different length.
  SizeChanged { from: u64, to: u64 },
  /// Same length, different mtime.
  TimeChanged { from: i64, to: i64 },
  /// Same length and time, different SHA-256.
  ContentChanged,
  /// Checksum mode was asked for and a digest was missing for one side, so the
  /// file is uploaded rather than assumed unchanged.
  ChecksumUnavailable,
}

/// One file the sync will push.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SyncUpload {
  pub rel: String,
  pub local: String,
  pub remote: String,
  pub size: u64,
  pub reason: UploadReason,
}

/// One file the sync will leave alone.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SyncSkip {
  pub rel: String,
  pub size: u64,
}

/// Host names that become one file on a case-insensitive destination.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CaseCollision {
  /// The single name they all collapse onto.
  pub lowered: String,
  pub paths: Vec<String>,
}

/// Everything a sync is going to do, decided before anything is sent.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SyncPlan {
  pub upload: Vec<SyncUpload>,
  pub skip: Vec<SyncSkip>,
  /// Guest paths to delete, absolute. Empty unless
  /// [`SyncOptions::delete_extraneous`].
  pub remove: Vec<String>,
  pub collisions: Vec<CaseCollision>,
  pub upload_bytes: u64,
  pub skipped_bytes: u64,
}

impl SyncPlan {
  /// True when the plan can be carried out as it stands.
  pub fn is_runnable(&self, options: &SyncOptions) -> bool {
    self.collisions.is_empty() || options.allow_case_collisions
  }

  /// The refusal to show when it cannot.
  pub fn refusal(&self) -> Option<String> {
    let first = self.collisions.first()?;
    Some(format!(
      "{} file names differ only in case, and the destination on the device is case-insensitive, \
       so they would overwrite each other. The first clash is {}. Rename them, choose a \
       destination outside /sdcard, or allow the clash explicitly.",
      self.collisions.len(),
      first.paths.join(" and ")
    ))
  }
}

/// Find host paths that collapse together on a case-insensitive volume. Pure.
pub fn case_collisions(relatives: &[String]) -> Vec<CaseCollision> {
  let mut buckets: BTreeMap<String, Vec<String>> = BTreeMap::new();
  for rel in relatives {
    buckets
      .entry(rel.to_lowercase())
      .or_default()
      .push(rel.clone());
  }
  buckets
    .into_iter()
    .filter(|(_, paths)| paths.len() > 1)
    .map(|(lowered, mut paths)| {
      paths.sort();
      CaseCollision { lowered, paths }
    })
    .collect()
}

/// The guest and host mtimes are allowed to differ by this much and still count
/// as equal. `adb push` reproduces the host mtime exactly on this device, so
/// the tolerance only absorbs a filesystem that stores mtimes at two-second
/// resolution (FAT, and anything on a Windows host formatted that way).
const MTIME_TOLERANCE_SECS: i64 = 2;

/// Decide the whole sync before anything is sent. Pure.
pub fn plan_sync(
  host: &[HostFile],
  remote: &[RemoteFile],
  guest_dir: &str,
  options: &SyncOptions,
  digests: &SyncDigests,
) -> SyncPlan {
  let mut plan = SyncPlan::default();
  let remote_by_rel: BTreeMap<&str, &RemoteFile> = remote
    .iter()
    .map(|file| (file.rel.as_str(), file))
    .collect();

  for file in host {
    let remote_path = guest_join(guest_dir, &file.rel);
    let reason = match remote_by_rel.get(file.rel.as_str()) {
      None => Some(UploadReason::New),
      Some(existing) => compare(file, existing, options.compare, digests),
    };
    match reason {
      Some(reason) => {
        plan.upload_bytes = plan.upload_bytes.saturating_add(file.size);
        plan.upload.push(SyncUpload {
          rel: file.rel.clone(),
          local: file.absolute.clone(),
          remote: remote_path,
          size: file.size,
          reason,
        });
      }
      None => {
        plan.skipped_bytes = plan.skipped_bytes.saturating_add(file.size);
        plan.skip.push(SyncSkip {
          rel: file.rel.clone(),
          size: file.size,
        });
      }
    }
  }

  if options.delete_extraneous {
    let host_rels: BTreeSet<&str> = host.iter().map(|file| file.rel.as_str()).collect();
    // On a case-insensitive destination the guest's `Readme.md` IS the host's
    // `README.md`, so comparing case-sensitively there would delete a file the
    // sync had just written.
    let host_folded: BTreeSet<String> = host.iter().map(|file| file.rel.to_lowercase()).collect();
    for file in remote {
      let known = if options.target_is_case_insensitive {
        host_folded.contains(&file.rel.to_lowercase())
      } else {
        host_rels.contains(file.rel.as_str())
      };
      if !known {
        plan.remove.push(file.path.clone());
      }
    }
    plan.remove.sort();
  }

  if options.target_is_case_insensitive {
    let relatives: Vec<String> = host.iter().map(|file| file.rel.clone()).collect();
    plan.collisions = case_collisions(&relatives);
  }
  plan
}

/// `Some(reason)` when the file has to be uploaded, `None` when it can be
/// skipped. Pure.
fn compare(
  host: &HostFile,
  remote: &RemoteFile,
  mode: SyncCompare,
  digests: &SyncDigests,
) -> Option<UploadReason> {
  if host.size != remote.size {
    return Some(UploadReason::SizeChanged {
      from: remote.size,
      to: host.size,
    });
  }
  match mode {
    SyncCompare::SizeOnly => None,
    SyncCompare::SizeAndTime => {
      if (host.mtime_secs - remote.mtime_secs).abs() > MTIME_TOLERANCE_SECS {
        Some(UploadReason::TimeChanged {
          from: remote.mtime_secs,
          to: host.mtime_secs,
        })
      } else {
        None
      }
    }
    SyncCompare::Checksum => {
      match (digests.host.get(&host.rel), digests.remote.get(&remote.rel)) {
        (Some(host_digest), Some(remote_digest)) => {
          (host_digest != remote_digest).then_some(UploadReason::ContentChanged)
        }
        // Rather than assume, upload. A missing digest means the device could
        // not hash the file, and the safe reading of that is "it may differ".
        _ => Some(UploadReason::ChecksumUnavailable),
      }
    }
  }
}

// ---------------------------------------------------------------------------
// IO
// ---------------------------------------------------------------------------

/// List a guest directory.
///
/// A destination that does not exist yet is an **empty** listing, not an error.
/// Captured: `find /sdcard/NoSuchDirXyz -type f …` prints
/// `find: '/sdcard/NoSuchDirXyz': No such file or directory` and exits 1, which
/// is the normal state of a folder about to be created by the first push.
pub async fn list_guest_dir(
  adb: &Adb,
  serial: &Serial,
  dir: &str,
) -> Result<Vec<RemoteFile>, AppsError> {
  let args = find_stat_args(dir);
  let captured = shell::run(adb, serial, &args, Quoting::Quoted, SHELL_TIMEOUT).await?;
  let text = captured.stdout_text();
  if !captured.success() {
    let stderr = captured.stderr_text();
    if stderr.contains("No such file or directory") {
      return Ok(Vec::new());
    }
    if !text.trim().is_empty() {
      // `find` reports per-entry problems and keeps going; a partial listing is
      // still worth having, and the missing entries simply look new.
      return Ok(parse_stat_lines(&text, dir));
    }
    return Err(AppsError::Rejected(format!(
      "Could not list {dir} on the device: {}",
      if stderr.is_empty() {
        "find printed nothing".to_string()
      } else {
        stderr
      }
    )));
  }
  Ok(parse_stat_lines(&text, dir))
}

/// SHA-256 every file in a guest directory.
pub async fn guest_digests(
  adb: &Adb,
  serial: &Serial,
  dir: &str,
) -> Result<BTreeMap<String, String>, AppsError> {
  let args = vec![
    "find".to_string(),
    dir.to_string(),
    "-type".to_string(),
    "f".to_string(),
    "-exec".to_string(),
    "sha256sum".to_string(),
    "{}".to_string(),
    "+".to_string(),
  ];
  let captured = shell::run(adb, serial, &args, Quoting::Quoted, SHELL_TIMEOUT).await?;
  Ok(parse_sha256sums(&captured.stdout_text(), dir))
}

/// SHA-256 one host file. Blocking.
pub fn host_digest(path: &Path) -> Result<String, AppsError> {
  use sha2::{Digest, Sha256};
  use std::io::Read;
  let mut file = std::fs::File::open(path)
    .map_err(|e| AppsError::Io(format!("Cannot read {}: {e}", path.display())))?;
  let mut hasher = Sha256::new();
  let mut buffer = [0u8; 64 * 1024];
  loop {
    let read = file
      .read(&mut buffer)
      .map_err(|e| AppsError::Io(format!("Cannot read {}: {e}", path.display())))?;
    if read == 0 {
      break;
    }
    hasher.update(&buffer[..read]);
  }
  Ok(
    hasher
      .finalize()
      .iter()
      .map(|byte| format!("{byte:02x}"))
      .collect(),
  )
}

/// SHA-256 every host file in a walk, on the blocking pool.
pub async fn host_digests(files: Vec<HostFile>) -> Result<BTreeMap<String, String>, AppsError> {
  tauri::async_runtime::spawn_blocking(move || {
    let mut map = BTreeMap::new();
    for file in &files {
      // A file that cannot be hashed simply has no entry, and `compare` treats
      // a missing digest as "upload it" rather than "assume unchanged".
      if let Ok(digest) = host_digest(Path::new(&file.absolute)) {
        map.insert(file.rel.clone(), digest);
      }
    }
    Ok(map)
  })
  .await
  .unwrap_or_else(|_| {
    Err(AppsError::Io(
      "Hashing the folder was cancelled.".to_string(),
    ))
  })
}

/// Delete guest files. Best effort, one `rm -f` per batch.
///
/// Only paths the plan produced are ever passed here, and every one of them was
/// built by joining onto a destination that [`validate_guest_dir`] has already
/// refused `..` for.
pub async fn remove_guest_files(
  adb: &Adb,
  serial: &Serial,
  paths: &[String],
) -> Result<Vec<String>, AppsError> {
  let mut failed = Vec::new();
  for chunk in paths.chunks(64) {
    let mut args = vec!["rm".to_string(), "-f".to_string()];
    args.extend(chunk.iter().cloned());
    let captured = shell::run(adb, serial, &args, Quoting::Quoted, SHELL_TIMEOUT).await?;
    if !captured.success() {
      failed.extend(chunk.iter().cloned());
    }
  }
  Ok(failed)
}

#[cfg(test)]
mod tests {
  use super::*;

  // -- guest paths ---------------------------------------------------------

  /// `/sdcard` is a symlink to `/storage/self/primary`, and the FUSE mount also
  /// shows up as `/storage/emulated` and `/mnt/user/0/emulated` — all four
  /// captured from `mount` and `ls -ld` on this device.
  #[test]
  fn every_alias_of_the_emulated_volume_is_recognised() {
    for path in [
      "/sdcard",
      "/sdcard/",
      "/sdcard/Download/x",
      "/storage/emulated/0/Music",
      "/storage/self/primary/DCIM",
      "/mnt/user/0/emulated/0/x",
    ] {
      assert!(is_fuse_storage_path(path), "{path} is emulated storage");
    }
    for path in ["/data/local/tmp", "/system", "/sdcardish", "/", "/storage"] {
      assert!(!is_fuse_storage_path(path), "{path} is not");
    }
  }

  #[test]
  fn the_storage_note_names_all_three_surprises() {
    let note = storage_note("/sdcard/Download").expect("a note");
    assert!(note.contains("case-insensitive"), "{note}");
    assert!(note.contains("chmod"), "{note}");
    assert!(note.contains("noexec"), "{note}");
    assert_eq!(storage_note("/data/local/tmp"), None);
  }

  #[test]
  fn a_destination_that_could_escape_itself_is_refused() {
    assert_eq!(
      validate_guest_dir("/sdcard/Download/").expect("ok"),
      "/sdcard/Download"
    );
    assert!(
      validate_guest_dir("sdcard/Download").is_err(),
      "must be absolute"
    );
    let error = validate_guest_dir("/sdcard/../data/local/tmp").expect_err("traversal");
    assert!(error.to_string().contains(".."), "{error}");
    assert!(validate_guest_dir("/").is_err());
    assert!(validate_guest_dir("").is_err());
    assert!(validate_guest_dir("-rf").is_err());
  }

  #[test]
  fn joining_and_splitting_a_guest_path_round_trips() {
    assert_eq!(guest_join("/sdcard/x", "a/b.txt"), "/sdcard/x/a/b.txt");
    assert_eq!(guest_join("/sdcard/x/", "a/b.txt"), "/sdcard/x/a/b.txt");
    assert_eq!(guest_join("/sdcard/x", "/a.txt"), "/sdcard/x/a.txt");
    assert_eq!(
      guest_join("/sdcard/x", "sub\\file.txt"),
      "/sdcard/x/sub/file.txt",
      "a relative path computed on Windows must not carry a backslash to the device"
    );
    assert_eq!(
      guest_relative("/sdcard/x", "/sdcard/x/a/b.txt").as_deref(),
      Some("a/b.txt")
    );
    assert_eq!(
      guest_relative("/sdcard/x/", "/sdcard/x/a.txt").as_deref(),
      Some("a.txt")
    );
    assert_eq!(guest_relative("/sdcard/x", "/sdcard/y/a.txt"), None);
    assert_eq!(guest_relative("/sdcard/x", "/sdcard/x"), None);
  }

  // -- parsers -------------------------------------------------------------

  #[test]
  fn the_find_argv_batches_stat_calls_instead_of_forking_per_file() {
    let args = find_stat_args("/sdcard/x");
    assert_eq!(
      args,
      vec![
        "find",
        "/sdcard/x",
        "-type",
        "f",
        "-exec",
        "stat",
        "-c",
        "%s %Y %n",
        "{}",
        "+"
      ]
    );
    assert_eq!(
      args.last().map(String::as_str),
      Some("+"),
      "'+' batches; ';' forks per file"
    );
  }

  /// Captured verbatim from the device, including the path with two spaces in
  /// it — the reason the parser splits exactly twice.
  #[test]
  fn a_guest_path_containing_spaces_survives_parsing() {
    let files = parse_stat_lines(
      "2 1787968196 /sdcard/EFEmpty/a b/c d.txt",
      "/sdcard/EFEmpty",
    );
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].rel, "a b/c d.txt");
    assert_eq!(files[0].size, 2);
    assert_eq!(files[0].mtime_secs, 1787968196);
    assert_eq!(files[0].path, "/sdcard/EFEmpty/a b/c d.txt");
  }

  /// Also captured: three files under one root, in the order `find` walked them.
  #[test]
  fn a_multi_file_listing_parses_and_sorts() {
    let text = "10 1787967262 /sdcard/EmuFleetSync/deep/one.txt\n\
                10 1787967262 /sdcard/EmuFleetSync/tree/one.txt\n\
                10 1787967262 /sdcard/EmuFleetSync/tree/sub/two.txt\n";
    let files = parse_stat_lines(text, "/sdcard/EmuFleetSync");
    assert_eq!(
      files.iter().map(|f| f.rel.as_str()).collect::<Vec<_>>(),
      vec!["deep/one.txt", "tree/one.txt", "tree/sub/two.txt"]
    );
  }

  #[test]
  fn a_line_that_is_not_three_fields_is_skipped_not_guessed_at() {
    let text = "find: '/sdcard/x': Permission denied\n\
                notanumber 123 /sdcard/x/a\n\
                12 notanumber /sdcard/x/b\n\
                7 1 /sdcard/x/c\n\
                \n";
    let files = parse_stat_lines(text, "/sdcard/x");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].rel, "c");
  }

  #[test]
  fn a_file_outside_the_base_is_not_claimed_as_relative() {
    assert!(parse_stat_lines("1 1 /elsewhere/a", "/sdcard/x").is_empty());
  }

  /// `sha256sum` separates the digest from the path with **two** spaces.
  #[test]
  fn sha256sum_output_parses_and_rejects_anything_that_is_not_a_digest() {
    let text = "d07e1fcbd227ad312e0151e451c825b188a99f67f1ca8f1d6db398532f54310c  /sdcard/x/a.txt\n\
                short  /sdcard/x/b.txt\n\
                zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz  /sdcard/x/c.txt\n";
    let map = parse_sha256sums(text, "/sdcard/x");
    assert_eq!(map.len(), 1);
    assert_eq!(
      map.get("a.txt").map(String::as_str),
      Some("d07e1fcbd227ad312e0151e451c825b188a99f67f1ca8f1d6db398532f54310c")
    );
  }

  // -- collisions ----------------------------------------------------------

  /// The hazard measured on this device: writing `file.txt` where `File.txt`
  /// exists overwrote `File.txt` and left one file behind.
  #[test]
  fn names_that_differ_only_in_case_are_found() {
    let relatives: Vec<String> = ["Readme.md", "README.md", "src/A.rs", "notes.txt"]
      .iter()
      .map(|s| s.to_string())
      .collect();
    let collisions = case_collisions(&relatives);
    assert_eq!(collisions.len(), 1);
    assert_eq!(collisions[0].lowered, "readme.md");
    assert_eq!(collisions[0].paths, vec!["README.md", "Readme.md"]);
  }

  #[test]
  fn a_tree_with_no_clashes_reports_none() {
    let relatives: Vec<String> = ["a.txt", "b/c.txt"].iter().map(|s| s.to_string()).collect();
    assert!(case_collisions(&relatives).is_empty());
    assert!(case_collisions(&[]).is_empty());
  }

  // -- planning ------------------------------------------------------------

  fn host(rel: &str, size: u64, mtime: i64) -> HostFile {
    HostFile {
      rel: rel.to_string(),
      absolute: format!("/host/root/{rel}"),
      size,
      mtime_secs: mtime,
    }
  }

  fn remote(rel: &str, size: u64, mtime: i64) -> RemoteFile {
    RemoteFile {
      rel: rel.to_string(),
      path: format!("/sdcard/dest/{rel}"),
      size,
      mtime_secs: mtime,
    }
  }

  #[test]
  fn an_empty_destination_uploads_everything() {
    let plan = plan_sync(
      &[host("a.txt", 10, 100), host("b/c.txt", 20, 100)],
      &[],
      "/sdcard/dest",
      &SyncOptions::default(),
      &SyncDigests::default(),
    );
    assert_eq!(plan.upload.len(), 2);
    assert_eq!(plan.upload_bytes, 30);
    assert!(plan.skip.is_empty());
    assert_eq!(plan.upload[0].remote, "/sdcard/dest/a.txt");
    assert_eq!(plan.upload[1].remote, "/sdcard/dest/b/c.txt");
    assert!(matches!(plan.upload[0].reason, UploadReason::New));
  }

  /// The whole point of the manifest: a second sync of an untouched folder does
  /// nothing. This is only sound because `adb push` reproduces the host mtime
  /// exactly, which was measured.
  #[test]
  fn an_unchanged_tree_uploads_nothing_at_all() {
    let files = vec![
      host("a.txt", 10, 1787967262),
      host("b/c.txt", 20, 1787967262),
    ];
    let there = vec![
      remote("a.txt", 10, 1787967262),
      remote("b/c.txt", 20, 1787967262),
    ];
    let plan = plan_sync(
      &files,
      &there,
      "/sdcard/dest",
      &SyncOptions::default(),
      &SyncDigests::default(),
    );
    assert!(plan.upload.is_empty());
    assert_eq!(plan.skip.len(), 2);
    assert_eq!(plan.skipped_bytes, 30);
    assert_eq!(plan.upload_bytes, 0);
  }

  #[test]
  fn a_changed_length_is_uploaded_whatever_the_mode() {
    for mode in [
      SyncCompare::SizeOnly,
      SyncCompare::SizeAndTime,
      SyncCompare::Checksum,
    ] {
      let plan = plan_sync(
        &[host("a.txt", 11, 100)],
        &[remote("a.txt", 10, 100)],
        "/sdcard/dest",
        &SyncOptions {
          compare: mode,
          ..SyncOptions::default()
        },
        &SyncDigests::default(),
      );
      assert_eq!(plan.upload.len(), 1, "{mode:?}");
      assert_eq!(
        plan.upload[0].reason,
        UploadReason::SizeChanged { from: 10, to: 11 }
      );
    }
  }

  #[test]
  fn size_only_mode_misses_a_same_length_edit_and_says_so_by_skipping() {
    let plan = plan_sync(
      &[host("a.txt", 10, 999)],
      &[remote("a.txt", 10, 100)],
      "/sdcard/dest",
      &SyncOptions {
        compare: SyncCompare::SizeOnly,
        ..SyncOptions::default()
      },
      &SyncDigests::default(),
    );
    assert!(plan.upload.is_empty());
  }

  #[test]
  fn a_two_second_clock_difference_is_tolerated_but_a_larger_one_is_not() {
    let same = plan_sync(
      &[host("a.txt", 10, 102)],
      &[remote("a.txt", 10, 100)],
      "/sdcard/dest",
      &SyncOptions::default(),
      &SyncDigests::default(),
    );
    assert!(
      same.upload.is_empty(),
      "two seconds is within FAT's resolution"
    );
    let different = plan_sync(
      &[host("a.txt", 10, 103)],
      &[remote("a.txt", 10, 100)],
      "/sdcard/dest",
      &SyncOptions::default(),
      &SyncDigests::default(),
    );
    assert_eq!(
      different.upload[0].reason,
      UploadReason::TimeChanged { from: 100, to: 103 }
    );
  }

  /// The case size+time cannot see: same length, same second, different bytes.
  #[test]
  fn checksum_mode_catches_an_edit_that_size_and_time_cannot() {
    let digests = SyncDigests {
      host: [("a.txt".to_string(), "aa".repeat(32))]
        .into_iter()
        .collect(),
      remote: [("a.txt".to_string(), "bb".repeat(32))]
        .into_iter()
        .collect(),
    };
    let plan = plan_sync(
      &[host("a.txt", 10, 100)],
      &[remote("a.txt", 10, 100)],
      "/sdcard/dest",
      &SyncOptions {
        compare: SyncCompare::Checksum,
        ..SyncOptions::default()
      },
      &digests,
    );
    assert_eq!(plan.upload.len(), 1);
    assert_eq!(plan.upload[0].reason, UploadReason::ContentChanged);
  }

  #[test]
  fn matching_checksums_skip() {
    let same = "cc".repeat(32);
    let digests = SyncDigests {
      host: [("a.txt".to_string(), same.clone())].into_iter().collect(),
      remote: [("a.txt".to_string(), same)].into_iter().collect(),
    };
    let plan = plan_sync(
      &[host("a.txt", 10, 100)],
      &[remote("a.txt", 10, 100)],
      "/sdcard/dest",
      &SyncOptions {
        compare: SyncCompare::Checksum,
        ..SyncOptions::default()
      },
      &digests,
    );
    assert!(plan.upload.is_empty());
  }

  /// A digest the device could not produce must not be read as "unchanged".
  #[test]
  fn a_missing_digest_uploads_rather_than_assumes() {
    let plan = plan_sync(
      &[host("a.txt", 10, 100)],
      &[remote("a.txt", 10, 100)],
      "/sdcard/dest",
      &SyncOptions {
        compare: SyncCompare::Checksum,
        ..SyncOptions::default()
      },
      &SyncDigests::default(),
    );
    assert_eq!(plan.upload[0].reason, UploadReason::ChecksumUnavailable);
  }

  // -- deletion ------------------------------------------------------------

  #[test]
  fn nothing_is_deleted_unless_it_was_asked_for() {
    let plan = plan_sync(
      &[host("a.txt", 1, 1)],
      &[remote("a.txt", 1, 1), remote("stale.txt", 1, 1)],
      "/sdcard/dest",
      &SyncOptions::default(),
      &SyncDigests::default(),
    );
    assert!(plan.remove.is_empty());
  }

  #[test]
  fn an_extraneous_guest_file_is_removed_when_asked() {
    let plan = plan_sync(
      &[host("a.txt", 1, 1)],
      &[remote("a.txt", 1, 1), remote("sub/stale.txt", 1, 1)],
      "/sdcard/dest",
      &SyncOptions {
        delete_extraneous: true,
        ..SyncOptions::default()
      },
      &SyncDigests::default(),
    );
    assert_eq!(plan.remove, vec!["/sdcard/dest/sub/stale.txt"]);
  }

  /// The bug this guards: on `/sdcard`, the guest's `Readme.md` **is** the host's
  /// `README.md`. Comparing case-sensitively would list it as extraneous and
  /// delete the file the sync had just written.
  #[test]
  fn deletion_folds_case_on_a_case_insensitive_destination() {
    let options = SyncOptions {
      delete_extraneous: true,
      target_is_case_insensitive: true,
      ..SyncOptions::default()
    };
    let plan = plan_sync(
      &[host("README.md", 1, 1)],
      &[remote("Readme.md", 1, 1)],
      "/sdcard/dest",
      &options,
      &SyncDigests::default(),
    );
    assert!(
      plan.remove.is_empty(),
      "the guest file is the one we just wrote, under the name the volume kept"
    );
    // The same pair on a case-sensitive destination really are two files.
    let sensitive = SyncOptions {
      delete_extraneous: true,
      target_is_case_insensitive: false,
      ..SyncOptions::default()
    };
    let plan = plan_sync(
      &[host("README.md", 1, 1)],
      &[remote("Readme.md", 1, 1)],
      "/data/local/tmp/dest",
      &sensitive,
      &SyncDigests::default(),
    );
    assert_eq!(plan.remove.len(), 1);
  }

  // -- collisions in a plan ------------------------------------------------

  #[test]
  fn a_case_clash_makes_the_plan_refuse_to_run() {
    let options = SyncOptions {
      target_is_case_insensitive: true,
      ..SyncOptions::default()
    };
    let plan = plan_sync(
      &[host("Readme.md", 1, 1), host("README.md", 2, 1)],
      &[],
      "/sdcard/dest",
      &options,
      &SyncDigests::default(),
    );
    assert_eq!(plan.collisions.len(), 1);
    assert!(!plan.is_runnable(&options));
    let refusal = plan.refusal().expect("a refusal");
    assert!(refusal.contains("README.md"), "{refusal}");
    assert!(refusal.contains("Readme.md"), "{refusal}");
    assert!(refusal.contains("case-insensitive"), "{refusal}");
  }

  #[test]
  fn the_same_pair_is_fine_on_a_case_sensitive_destination() {
    let options = SyncOptions::default();
    let plan = plan_sync(
      &[host("Readme.md", 1, 1), host("README.md", 2, 1)],
      &[],
      "/data/local/tmp/dest",
      &options,
      &SyncDigests::default(),
    );
    assert!(plan.collisions.is_empty());
    assert!(plan.is_runnable(&options));
    assert_eq!(plan.refusal(), None);
  }

  #[test]
  fn a_clash_can_be_allowed_explicitly() {
    let options = SyncOptions {
      target_is_case_insensitive: true,
      allow_case_collisions: true,
      ..SyncOptions::default()
    };
    let plan = plan_sync(
      &[host("Readme.md", 1, 1), host("README.md", 2, 1)],
      &[],
      "/sdcard/dest",
      &options,
      &SyncDigests::default(),
    );
    assert_eq!(plan.collisions.len(), 1);
    assert!(plan.is_runnable(&options));
  }

  // -- the host walk -------------------------------------------------------

  #[test]
  fn a_host_walk_finds_every_file_with_a_posix_relative_path() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(dir.path().join("sub/deeper")).expect("mkdir");
    std::fs::write(dir.path().join("a.txt"), b"aaa").expect("write");
    std::fs::write(dir.path().join("sub/b.txt"), b"bb").expect("write");
    std::fs::write(dir.path().join("sub/deeper/c.txt"), b"c").expect("write");
    let files = walk_host_dir(dir.path()).expect("walk");
    assert_eq!(
      files.iter().map(|f| f.rel.as_str()).collect::<Vec<_>>(),
      vec!["a.txt", "sub/b.txt", "sub/deeper/c.txt"]
    );
    assert_eq!(files[0].size, 3);
    assert!(files[0].mtime_secs > 0);
    assert!(files[2].absolute.ends_with("c.txt"));
  }

  #[test]
  fn an_empty_folder_walks_to_nothing_rather_than_failing() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert!(walk_host_dir(dir.path()).expect("walk").is_empty());
  }

  #[test]
  fn pointing_the_walk_at_a_file_is_refused_by_name() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("a.txt");
    std::fs::write(&file, b"x").expect("write");
    let error = walk_host_dir(&file).expect_err("not a folder");
    assert!(error.to_string().contains("a.txt"), "{error}");
    assert!(error.to_string().contains("not a folder"), "{error}");
  }

  /// A symlink pointing at an ancestor would make a naive walk run forever.
  #[cfg(unix)]
  #[test]
  fn a_symlink_loop_does_not_hang_the_walk() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(dir.path().join("sub")).expect("mkdir");
    std::fs::write(dir.path().join("sub/a.txt"), b"a").expect("write");
    std::os::unix::fs::symlink(dir.path(), dir.path().join("sub/loop")).expect("symlink");
    let files = walk_host_dir(dir.path()).expect("walk");
    assert_eq!(
      files.iter().map(|f| f.rel.as_str()).collect::<Vec<_>>(),
      vec!["sub/a.txt"]
    );
  }

  /// The digest has to agree with the device's own `sha256sum`, or checksum
  /// mode would upload every file forever. The expected value is the one the
  /// device printed for a file holding `LOWER\n`:
  ///
  /// ```text
  /// $ adb -s emulator-5554 shell sha256sum /sdcard/EmuFleetCase/File.txt
  /// d07e1fcbd227ad312e0151e451c825b188a99f67f1ca8f1d6db398532f54310c  /sdcard/EmuFleetCase/File.txt
  /// ```
  #[test]
  fn a_host_digest_agrees_with_the_devices_own_sha256sum() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("a.txt");
    std::fs::write(&path, b"LOWER\n").expect("write");
    assert_eq!(
      host_digest(&path).expect("digest"),
      "d07e1fcbd227ad312e0151e451c825b188a99f67f1ca8f1d6db398532f54310c"
    );
  }

  #[test]
  fn a_missing_host_file_cannot_be_hashed_and_says_so() {
    let error = host_digest(Path::new("/definitely/not/here.txt")).expect_err("missing");
    assert!(error.to_string().contains("here.txt"), "{error}");
  }
}
