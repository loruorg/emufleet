//! Cloning an AVD into a brand-new device.
//!
//! A clone is a full copy: the `<name>.avd` directory, a fresh pointer
//! `<name>.ini` beside it, and a new [`crate::device::Device`] record with a
//! new uuid, a new `emufleet_<uuid>` AVD name and its own userdata. It is not
//! a link, a snapshot or a read-only overlay — the two devices share nothing
//! after the copy finishes, which is the difference between this and
//! [`super::instances`].
//!
//! # The four things a copy must change
//!
//! Copying the bytes is the easy part. An AVD that is copied and nothing else
//! is broken in four specific ways, and each is fixed here:
//!
//! 1. **The pointer `.ini`'s `path=` still names the source directory.** The
//!    emulator resolves an AVD through `$ANDROID_AVD_HOME/<name>.ini`, and that
//!    file's `path=` is an absolute path. Verified on this machine, where
//!    `~/.android/avd/Pixel_9a.ini` reads
//!    `path=/Users/user/.android/avd/Pixel_9a_2.avd` — the pointer's own name
//!    and the directory it names are genuinely allowed to differ, so a copied
//!    pointer silently boots the *source* AVD.
//! 2. **`config.ini` still carries the source's `AvdId` and display name.**
//!    Both are rewritten through [`crate::avd::ini::IniFile`], which patches
//!    the two keys and writes every other byte back exactly as it found it.
//!    Regenerating the file instead would drop `hw.device.hash2`, the
//!    `fastboot.*` block, `target=`, `sdcard.size` and everything Android
//!    Studio has added.
//! 3. **The lock files come with it.** `hardware-qemu.ini.lock` holds the pid
//!    of whatever last had the *source* open (verified: see
//!    [`super::instances::parse_lock_pid`]), and the emulator refuses to boot
//!    an AVD whose locks look held. They are not copied at all, and
//!    [`purge_locks`] sweeps the finished copy in case a future emulator
//!    version adds one this list does not know about.
//! 4. **`hardware-qemu.ini` names the source's disks.** Read off a live AVD on
//!    this machine:
//!    `disk.dataPartition.path = /Users/user/.android/avd/../avd/Pixel_9a_2.avd/userdata-qemu.img`,
//!    plus `avd.name` and `avd.id`. The emulator regenerates this file at every
//!    boot, so the copy is pure liability; it is skipped.
//!
//! # Progress
//!
//! A clone copies gigabytes — the `userdata-qemu.img.qcow2` of a real AVD on
//! this machine is 10.4 GB — so the copy is chunked and reports bytes as it
//! goes, and is cancellable between chunks. The deliberate cost of chunking is
//! that a platform's copy-on-write file clone (APFS `clonefile`, Btrfs reflink)
//! is not used; a silent instant "copy" with no progress and no cancel is the
//! wrong trade for an operation a user is watching.

use super::FleetError;
use crate::avd::ini::IniFile;
use crate::sdk::installer::CancellationToken;
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Size of one copy chunk. Large enough that the per-chunk overhead is
/// irrelevant against a multi-gigabyte disk image, small enough that a cancel
/// lands within a few milliseconds.
pub const COPY_CHUNK: usize = 4 * 1024 * 1024;

/// The granularity at which a zero run becomes a hole. A file system block or
/// a multiple of one.
const SPARSE_BLOCK: usize = 64 * 1024;

/// Files inside the source `.avd` that are never copied.
///
/// Each entry is here for a reason that has been checked against a live AVD on
/// this machine, not because it looked like scratch.
pub const NEVER_COPIED: &[&str] = &[
  // Holds the pid of whatever last opened the SOURCE. A copy of it makes the
  // clone look busy to the very first launch.
  "hardware-qemu.ini.lock",
  // The multi-instance lock. Zero bytes, but its presence is the signal.
  "multiinstance.lock",
  // Regenerated at every boot, and the stored copy names the SOURCE's disk
  // paths, `avd.name` and `avd.id`.
  "hardware-qemu.ini",
  // A debug record of the source's last argv, including its `-ports` pair.
  "emu-launch-params.txt",
  // Per-installation window geometry, carrying a `uuid` two AVDs must not
  // share.
  "emulator-user.ini",
  // Scratch directory adb writes command temp files into.
  "tmpAdbCmds",
];

/// Suffix of the temp file [`IniFile::save`] writes. A crash can leave one
/// behind, and it is never worth copying.
pub const INI_TEMP_SUFFIX: &str = ".emufleet-tmp";

/// True when a directory entry must not be part of the clone.
///
/// Pure and case-insensitive: Windows and macOS both give case-insensitive
/// filesystems, so a `MultiInstance.lock` is the same file and must be skipped
/// the same way.
pub fn is_excluded(file_name: &str) -> bool {
  let lowered = file_name.to_ascii_lowercase();
  NEVER_COPIED
    .iter()
    .any(|name| name.eq_ignore_ascii_case(file_name))
    || lowered.ends_with(INI_TEMP_SUFFIX)
}

/// Lock files swept out of a finished copy.
///
/// [`is_excluded`] already stops these being copied. This is the belt to that
/// braces: a future emulator build can add a lock this list does not know, and
/// a clone that will not boot is a much worse failure than a stray sweep.
pub const LOCK_FILES: &[&str] = &["hardware-qemu.ini.lock", "multiinstance.lock"];

/// Where a clone reads from and writes to.
///
/// Computed by [`plan`], which is pure, so every path decision is testable
/// without touching a disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClonePlan {
  /// `<devices_dir>/<source_avd_name>.avd`.
  pub source_dir: PathBuf,
  /// `<devices_dir>/<source_avd_name>.ini`.
  pub source_pointer: PathBuf,
  /// `<devices_dir>/<new_avd_name>.avd`.
  pub target_dir: PathBuf,
  /// `<devices_dir>/<new_avd_name>.ini`.
  pub target_pointer: PathBuf,
  /// The new device's uuid.
  pub new_device_id: String,
  /// `emufleet_<new_device_id>`.
  pub new_avd_name: String,
}

/// Work out every path a clone will touch. Pure.
pub fn plan(devices_dir: &Path, source_avd_name: &str, new_device_id: &str) -> ClonePlan {
  let new_avd_name = format!("emufleet_{new_device_id}");
  ClonePlan {
    source_dir: devices_dir.join(format!("{source_avd_name}.avd")),
    source_pointer: devices_dir.join(format!("{source_avd_name}.ini")),
    target_dir: devices_dir.join(format!("{new_avd_name}.avd")),
    target_pointer: devices_dir.join(format!("{new_avd_name}.ini")),
    new_device_id: new_device_id.to_string(),
    new_avd_name,
  }
}

/// The label a clone gets when the user did not type one. Pure.
///
/// `Copy of X`, then `Copy of X (2)`, `(3)` … against the names already in the
/// catalog, so cloning the same device five times does not produce five rows
/// that read identically.
pub fn default_display_name(source_display_name: &str, existing: &[String]) -> String {
  let base = format!("Copy of {source_display_name}");
  if !existing.iter().any(|name| name == &base) {
    return base;
  }
  for suffix in 2..1000u32 {
    let candidate = format!("{base} ({suffix})");
    if !existing.iter().any(|name| name == &candidate) {
      return candidate;
    }
  }
  base
}

/// Reject a display name that would not survive the round trip. Pure.
///
/// A line break is the one that matters: the name is written into
/// `config.ini`'s `avd.ini.displayname`, and a newline there would inject a
/// second key. [`IniFile::set`] refuses it too; catching it here means the user
/// is told before gigabytes are copied rather than after.
pub fn validate_display_name(name: &str) -> Result<String, FleetError> {
  let trimmed = name.trim();
  if trimmed.is_empty() {
    return Err(FleetError::rejected(
      "The clone needs a name. Type one, or leave the field blank to use \"Copy of …\".",
    ));
  }
  if trimmed.chars().count() > 100 {
    return Err(FleetError::rejected(
      "That name is longer than 100 characters. Shorten it and try again.",
    ));
  }
  if let Some(bad) = trimmed.chars().find(|c| c.is_control()) {
    return Err(FleetError::rejected(format!(
      "The name contains a control character ({bad:?}), which cannot be written into the AVD's \
       config.ini. Remove it and try again."
    )));
  }
  Ok(trimmed.to_string())
}

/// How big the copy will be. Filled in by [`measure`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyTotals {
  pub files: u64,
  pub bytes: u64,
}

/// Which stage a clone has reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ClonePhase {
  /// Walking the source to work out how much there is.
  Measuring,
  /// Copying file data.
  Copying,
  /// Rewriting `config.ini`, the pointer `.ini`, and sweeping locks.
  Finishing,
  Done,
  Cancelled,
  Failed,
}

/// One progress tick, pushed to the UI as [`super::EVENT_CLONE_PROGRESS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloneProgress {
  /// The device being cloned. Also the key [`cancel`] takes, because a device
  /// can only be the source of one clone at a time.
  pub source_device_id: String,
  /// The id the clone will have once it exists.
  pub new_device_id: String,
  pub phase: ClonePhase,
  pub copied_bytes: u64,
  pub total_bytes: u64,
  pub copied_files: u64,
  pub total_files: u64,
  /// 0-100. Reported rather than computed in the UI so the two can never
  /// disagree about what "done" is.
  pub percent: u8,
  /// The file currently being copied, relative to the AVD directory.
  pub current_file: Option<String>,
  /// Set on [`ClonePhase::Failed`].
  pub message: Option<String>,
}

/// Progress as a whole percent. Pure.
///
/// A zero total is 100, not a divide by zero: an empty source really is fully
/// copied. The result never reaches 100 while bytes remain, so a UI can trust
/// it as a completion signal.
///
/// The multiply is done in `u128`. In `u64` it saturates for any byte count
/// past `u64::MAX / 100`, and a saturated numerator divided by the total gives
/// `1` — a bar that reads 1% when the copy is nearly finished. A test pins it.
pub fn percent(copied: u64, total: u64) -> u8 {
  if total == 0 {
    return 100;
  }
  let scaled = (u128::from(copied) * 100) / u128::from(total);
  let value = u8::try_from(scaled).unwrap_or(100);
  if value >= 100 && copied < total {
    99
  } else {
    value.min(100)
  }
}

/// The percentage to show for a phase. Pure.
///
/// [`percent`] alone is not enough, because it answers 100 for a zero total —
/// correct for "an empty source is fully copied", and badly wrong for the two
/// phases where nothing has been measured yet or the copy did not finish. A
/// `Measuring` event reporting 100%, or a `Failed` one reporting a complete
/// copy, is a bar that lies at exactly the moment the user is watching it.
pub fn phase_percent(phase: ClonePhase, done: CopyTotals, totals: CopyTotals) -> u8 {
  match phase {
    ClonePhase::Done => 100,
    // Nothing has been counted yet, so there is no fraction to report.
    ClonePhase::Measuring => 0,
    ClonePhase::Copying | ClonePhase::Finishing => percent(done.bytes, totals.bytes),
    // Whatever it reached, it did not finish, so it must never read as 100.
    ClonePhase::Failed | ClonePhase::Cancelled => {
      if totals.bytes == 0 {
        0
      } else {
        percent(done.bytes, totals.bytes).min(99)
      }
    }
  }
}

// ---------------------------------------------------------------------------
// Pure text rewrites
// ---------------------------------------------------------------------------

/// Rewrite a copied `config.ini` body for its new identity. Pure.
///
/// Only two keys change. Everything else — comments, spacing, line endings,
/// keys this app has never heard of — is written back byte for byte, because
/// the patch goes through [`IniFile`].
pub fn rewrite_config_body(
  body: &str,
  new_avd_name: &str,
  display_name: &str,
) -> Result<String, FleetError> {
  let mut ini = IniFile::parse(body);
  ini.set("AvdId", new_avd_name).map_err(|e| {
    FleetError::io(format!(
      "could not set AvdId in the clone's config.ini: {e}"
    ))
  })?;
  ini.set("avd.ini.displayname", display_name).map_err(|e| {
    FleetError::io(format!(
      "could not set avd.ini.displayname in the clone's config.ini: {e}"
    ))
  })?;
  Ok(ini.to_string_lossless())
}

/// Rewrite the source's pointer `.ini` to name the clone. Pure.
///
/// `path` becomes the clone's absolute directory and `path.rel` its basename,
/// matching what `avd_manager::create_avd` writes for a fresh AVD. `target=`,
/// `avd.ini.encoding` and anything else the file carries are left alone: the
/// clone runs the same system image as its source, so its target is the same.
pub fn rewrite_pointer_body(
  body: &str,
  target_dir: &str,
  new_avd_name: &str,
) -> Result<String, FleetError> {
  let mut ini = IniFile::parse(body);
  ini.set("path", target_dir).map_err(|e| {
    FleetError::io(format!(
      "could not set path in the clone's pointer .ini: {e}"
    ))
  })?;
  ini
    .set("path.rel", &format!("{new_avd_name}.avd"))
    .map_err(|e| {
      FleetError::io(format!(
        "could not set path.rel in the clone's pointer .ini: {e}"
      ))
    })?;
  Ok(ini.to_string_lossless())
}

/// The pointer `.ini` written when the source has none.
///
/// A device created by this app always has one, but an AVD adopted from
/// elsewhere may not, and a clone with no pointer is invisible to the emulator.
/// Same four keys `avdmanager` emits.
pub fn fallback_pointer_body(target_dir: &str, new_avd_name: &str, target: &str) -> String {
  let mut lines = vec![
    "avd.ini.encoding=UTF-8".to_string(),
    format!("path={target_dir}"),
    format!("path.rel={new_avd_name}.avd"),
  ];
  if !target.is_empty() {
    lines.push(format!("target={target}"));
  }
  lines.push(String::new());
  lines.join("\n")
}

// ---------------------------------------------------------------------------
// Filesystem
// ---------------------------------------------------------------------------

/// Walk the source and total up what will actually be copied.
///
/// Excluded entries and symlinks are left out of the total, so the progress bar
/// reaches 100 rather than stopping short of it.
pub fn measure(source_dir: &Path) -> Result<CopyTotals, FleetError> {
  let mut totals = CopyTotals::default();
  let mut stack = vec![source_dir.to_path_buf()];
  while let Some(dir) = stack.pop() {
    let entries = fs::read_dir(&dir)
      .map_err(|e| FleetError::io(format!("could not read {}: {e}", dir.display())))?;
    for entry in entries {
      let entry =
        entry.map_err(|e| FleetError::io(format!("could not read {}: {e}", dir.display())))?;
      let name = entry.file_name().to_string_lossy().into_owned();
      if is_excluded(&name) {
        continue;
      }
      let metadata = match entry.path().symlink_metadata() {
        Ok(metadata) => metadata,
        // A file that vanished between the listing and the stat is not a
        // failure; it simply is not part of the copy.
        Err(_) => continue,
      };
      if metadata.file_type().is_symlink() {
        continue;
      }
      if metadata.is_dir() {
        stack.push(entry.path());
      } else {
        totals.files += 1;
        totals.bytes = totals.bytes.saturating_add(metadata.len());
      }
    }
  }
  Ok(totals)
}

/// Everything a copy needs that is not a path.
pub struct CopyOptions<'a> {
  pub totals: CopyTotals,
  /// Called with (copied_bytes, copied_files, current relative path).
  pub on_progress: &'a mut dyn FnMut(u64, u64, &str),
  /// Polled between chunks. `true` unwinds the copy.
  pub is_cancelled: &'a dyn Fn() -> bool,
}

/// Copy the AVD directory, chunk by chunk, reporting as it goes.
///
/// The target directory is **removed on any failure or cancellation** before
/// the error is returned. A half-copied `.avd` is worse than none: it is
/// several gigabytes the user cannot see and the app has no record to retry
/// from, which is the exact failure `delete_avd_files` was hardened against on
/// the other side.
pub fn copy_tree(
  source_dir: &Path,
  target_dir: &Path,
  options: &mut CopyOptions<'_>,
) -> Result<CopyTotals, FleetError> {
  match copy_tree_inner(source_dir, target_dir, options) {
    Ok(copied) => Ok(copied),
    Err(error) => {
      if let Err(cleanup) = fs::remove_dir_all(target_dir)
        && cleanup.kind() != std::io::ErrorKind::NotFound
      {
        log::error!(
          "could not clean up the partial clone at {}: {cleanup}",
          target_dir.display()
        );
      }
      Err(error)
    }
  }
}

fn copy_tree_inner(
  source_dir: &Path,
  target_dir: &Path,
  options: &mut CopyOptions<'_>,
) -> Result<CopyTotals, FleetError> {
  fs::create_dir_all(target_dir)
    .map_err(|e| FleetError::io(format!("could not create {}: {e}", target_dir.display())))?;

  let mut done = CopyTotals::default();
  // (source, target) pairs, deepest last. An explicit stack rather than
  // recursion so a deeply nested tree cannot blow the thread stack.
  let mut stack = vec![(source_dir.to_path_buf(), target_dir.to_path_buf())];
  let mut buffer = vec![0u8; COPY_CHUNK];

  while let Some((from, into)) = stack.pop() {
    let entries = fs::read_dir(&from)
      .map_err(|e| FleetError::io(format!("could not read {}: {e}", from.display())))?;
    for entry in entries {
      if (options.is_cancelled)() {
        return Err(FleetError::cancelled("The clone"));
      }
      let entry =
        entry.map_err(|e| FleetError::io(format!("could not read {}: {e}", from.display())))?;
      let name = entry.file_name().to_string_lossy().into_owned();
      if is_excluded(&name) {
        continue;
      }
      let source_path = entry.path();
      let Ok(metadata) = source_path.symlink_metadata() else {
        continue;
      };
      if metadata.file_type().is_symlink() {
        log::warn!(
          "skipping the symlink {} while cloning: an AVD copy must not follow a link out of \
           its own directory",
          source_path.display()
        );
        continue;
      }
      let target_path = into.join(&name);
      if metadata.is_dir() {
        fs::create_dir_all(&target_path).map_err(|e| {
          FleetError::io(format!("could not create {}: {e}", target_path.display()))
        })?;
        stack.push((source_path, target_path));
        continue;
      }
      let relative = relative_label(source_dir, &source_path);
      copy_file(
        &source_path,
        &target_path,
        &mut buffer,
        &mut done,
        &relative,
        options,
      )?;
      done.files += 1;
      (options.on_progress)(done.bytes, done.files, &relative);
    }
  }

  // The measure and the copy are two separate walks. A source that shrank
  // between them means something wrote to the AVD while it was being copied,
  // which is exactly what the "stop it first" check exists to prevent, and the
  // clone it produces is quietly incomplete. Report it rather than hand back a
  // short copy as a success.
  if done.files < options.totals.files {
    return Err(FleetError::io(format!(
      "the AVD changed while it was being copied: {} of the {} files measured were still there \
       at the end. Make sure nothing else has the device open, then try again.",
      done.files, options.totals.files
    )));
  }
  Ok(done)
}

/// The path shown in a progress event: relative to the AVD directory, with
/// forward slashes so it reads the same on every platform.
fn relative_label(root: &Path, path: &Path) -> String {
  path
    .strip_prefix(root)
    .unwrap_or(path)
    .components()
    .map(|c| c.as_os_str().to_string_lossy().into_owned())
    .collect::<Vec<_>>()
    .join("/")
}

fn copy_file(
  source: &Path,
  target: &Path,
  buffer: &mut [u8],
  done: &mut CopyTotals,
  relative: &str,
  options: &mut CopyOptions<'_>,
) -> Result<(), FleetError> {
  if (options.is_cancelled)() {
    return Err(FleetError::cancelled("The clone"));
  }
  // On macOS `fs::copy` makes an APFS clone (`fclonefileat`): the copy takes
  // no time and no space until one side is written, and a sparse image stays
  // sparse. Elsewhere the chunk copy below skips the zero runs.
  if cfg!(target_os = "macos") {
    let copied = fs::copy(source, target).map_err(|e| {
      FleetError::io(format!(
        "could not copy {} to {}: {e}",
        source.display(),
        target.display()
      ))
    })?;
    done.bytes = done.bytes.saturating_add(copied);
    (options.on_progress)(done.bytes, done.files, relative);
    return Ok(());
  }
  copy_sparse(source, target, buffer, done, relative, options)
}

/// Copy in chunks and leave a hole for each run of zeros, so a sparse disk
/// image stays sparse. A plain copy wrote every zero and filled the image to
/// its full size on disk.
fn copy_sparse(
  source: &Path,
  target: &Path,
  buffer: &mut [u8],
  done: &mut CopyTotals,
  relative: &str,
  options: &mut CopyOptions<'_>,
) -> Result<(), FleetError> {
  let mut reader = fs::File::open(source)
    .map_err(|e| FleetError::io(format!("could not open {}: {e}", source.display())))?;
  let mut writer = fs::File::create(target)
    .map_err(|e| FleetError::io(format!("could not create {}: {e}", target.display())))?;
  let mut length: u64 = 0;
  loop {
    if (options.is_cancelled)() {
      return Err(FleetError::cancelled("The clone"));
    }
    let read = reader
      .read(buffer)
      .map_err(|e| FleetError::io(format!("could not read {}: {e}", source.display())))?;
    if read == 0 {
      break;
    }
    for block in buffer[..read].chunks(SPARSE_BLOCK) {
      if block.iter().all(|byte| *byte == 0) {
        writer
          .seek(SeekFrom::Current(block.len() as i64))
          .map_err(|e| FleetError::io(format!("could not write {}: {e}", target.display())))?;
      } else {
        writer
          .write_all(block)
          .map_err(|e| FleetError::io(format!("could not write {}: {e}", target.display())))?;
      }
    }
    length = length.saturating_add(read as u64);
    done.bytes = done.bytes.saturating_add(read as u64);
    (options.on_progress)(done.bytes, done.files, relative);
  }
  // A file that ends in a hole has to be given its length: the seek past the
  // end wrote nothing.
  writer
    .set_len(length)
    .and_then(|()| writer.flush())
    .map_err(|e| {
      FleetError::io(format!(
        "could not finish writing {}: {e}",
        target.display()
      ))
    })?;
  Ok(())
}

/// Delete every lock file left in a finished copy. Returns what it removed.
pub fn purge_locks(dir: &Path) -> Vec<PathBuf> {
  let mut removed = Vec::new();
  for name in LOCK_FILES {
    let path = dir.join(name);
    match fs::remove_file(&path) {
      Ok(()) => removed.push(path),
      Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
      Err(error) => log::warn!(
        "could not remove the stale lock {}: {error}. The clone may refuse to boot.",
        path.display()
      ),
    }
  }
  removed
}

/// Rewrite the copied `config.ini` in place.
pub fn rewrite_config(
  target_dir: &Path,
  new_avd_name: &str,
  display_name: &str,
) -> Result<(), FleetError> {
  let path = target_dir.join("config.ini");
  let body = fs::read_to_string(&path).map_err(|e| {
    FleetError::io(format!(
      "the clone has no readable config.ini at {}: {e}",
      path.display()
    ))
  })?;
  let rewritten = rewrite_config_body(&body, new_avd_name, display_name)?;
  write_atomically(&path, &rewritten)
}

/// Point every copied snapshot's `hardware.ini` at the clone.
///
/// A snapshot's `hardware.ini` names the AVD's directory, `avd.name` and
/// `avd.id`. The emulator compares it with the AVD it loads into, and a copy
/// that still names the source answers "different AVD configuration"
/// (verified on a real AVD). So without this a clone's snapshots cannot load,
/// and a clone that inherits a named boot policy cannot start. Returns how
/// many files it changed.
pub fn move_snapshot_configs(
  target_dir: &Path,
  source_dir: &Path,
  new_avd_name: &str,
) -> Result<usize, FleetError> {
  let snapshots = crate::snapshot::store::snapshots_dir(target_dir);
  let Ok(entries) = fs::read_dir(&snapshots) else {
    return Ok(0);
  };
  let moves = vec![(
    source_dir.to_string_lossy().into_owned(),
    target_dir.to_string_lossy().into_owned(),
  )];
  let mut changed = 0;
  for entry in entries.flatten() {
    let path = entry.path().join("hardware.ini");
    let Ok(body) = fs::read_to_string(&path) else {
      continue;
    };
    let moved = crate::snapshot::portable::rewrite_hardware_ini(&body, &moves, new_avd_name);
    if moved != body {
      write_atomically(&path, &moved)?;
      changed += 1;
    }
  }
  Ok(changed)
}

/// Write the clone's pointer `.ini`, patching the source's when there is one.
pub fn write_pointer(plan: &ClonePlan, api_target: &str) -> Result<(), FleetError> {
  let target_dir = plan
    .target_dir
    .to_str()
    .ok_or_else(|| {
      FleetError::io(format!(
        "the clone's path {} is not valid UTF-8, so it cannot be written into a pointer .ini",
        plan.target_dir.display()
      ))
    })?
    .to_string();
  let body = match fs::read_to_string(&plan.source_pointer) {
    Ok(source) => rewrite_pointer_body(&source, &target_dir, &plan.new_avd_name)?,
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
      log::warn!(
        "{} has no pointer .ini; writing a fresh one for the clone",
        plan.source_pointer.display()
      );
      fallback_pointer_body(&target_dir, &plan.new_avd_name, api_target)
    }
    Err(error) => {
      return Err(FleetError::io(format!(
        "could not read {}: {error}",
        plan.source_pointer.display()
      )));
    }
  };
  write_atomically(&plan.target_pointer, &body)
}

// ---------------------------------------------------------------------------
// Cancellation
// ---------------------------------------------------------------------------

/// In-flight clones, keyed by the **source** device id.
///
/// The source is the key rather than a generated clone id because it needs no
/// plumbing: a device can only be the source of one clone at a time, so the
/// caller already has everything it needs to cancel one, from the moment it
/// asks for it. A module-level singleton for the same reason
/// [`crate::sdk::installer`] uses one — managed state lives in `lib.rs`, which
/// this subsystem does not own.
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

/// Register a clone and hand back its cancel token. `Err` when that device is
/// already being cloned: two clones of one source would fight over the same
/// gigabytes of reads and the same cancel.
pub fn begin(source_device_id: &str) -> Result<CancellationToken, FleetError> {
  with_tokens(|tokens| {
    if tokens.contains_key(source_device_id) {
      return Err(FleetError::rejected(
        "That device is already being cloned. Wait for it to finish, or cancel it first.",
      ));
    }
    let token = CancellationToken::new();
    tokens.insert(source_device_id.to_string(), token.clone());
    Ok(token)
  })
}

/// Drop a clone's token. Always call this when a clone finishes, however it
/// finished, or a later cancel reports success against nothing.
pub fn end(source_device_id: &str) {
  with_tokens(|tokens| tokens.remove(source_device_id));
}

/// Cancel a running clone. `false` when nothing is cloning that device.
pub fn cancel(source_device_id: &str) -> bool {
  with_tokens(|tokens| match tokens.get(source_device_id) {
    Some(token) => {
      token.cancel();
      true
    }
    None => false,
  })
}

/// The source ids of every clone currently running.
pub fn in_flight() -> Vec<String> {
  let mut ids: Vec<String> = with_tokens(|tokens| tokens.keys().cloned().collect());
  ids.sort();
  ids
}

/// Write through a sibling temp file, so a crash mid-write cannot leave the
/// clone with a truncated `config.ini` or a pointer naming nothing.
fn write_atomically(path: &Path, body: &str) -> Result<(), FleetError> {
  let mut name = path
    .file_name()
    .map(|name| name.to_string_lossy().into_owned())
    .unwrap_or_else(|| "clone.ini".to_string());
  name.push_str(INI_TEMP_SUFFIX);
  let temp = path.with_file_name(name);
  fs::write(&temp, body)
    .map_err(|e| FleetError::io(format!("could not write {}: {e}", temp.display())))?;
  fs::rename(&temp, path).map_err(|e| {
    let _ = fs::remove_file(&temp);
    FleetError::io(format!("could not replace {}: {e}", path.display()))
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use tempfile::TempDir;

  /// The exact `config.ini` shape a live Android Studio AVD on this machine
  /// carries, abridged: a comment, mixed spacing, a suffixed disk size, and
  /// keys this app never writes.
  const CONFIG: &str = "\
# left behind by the emulator
AvdId=emufleet_source
PlayStore.enabled=true
avd.ini.displayname=My Pixel
disk.dataPartition.size=32G
hw.device.hash2=MD5:b5808f7769fd026afce59cb3aa3bb46c
hw.lcd.height = 2424
target=android-36
";

  /// A real pointer file from `~/.android/avd` on this machine. Note that its
  /// own name and the directory it points at are different, which is why the
  /// `path=` line has to be rewritten rather than trusted.
  const POINTER: &str = "\
avd.ini.encoding=UTF-8
path=/Users/user/.android/avd/Pixel_9a_2.avd
path.rel=avd/Pixel_9a_2.avd
target=android-36
";

  // -- pure: exclusions ------------------------------------------------------

  #[test]
  fn the_lock_files_are_never_copied() {
    assert!(is_excluded("hardware-qemu.ini.lock"));
    assert!(is_excluded("multiinstance.lock"));
    assert!(
      is_excluded("MultiInstance.lock"),
      "macOS and Windows filesystems are case-insensitive, so the skip must be too"
    );
  }

  #[test]
  fn the_files_that_name_the_source_are_never_copied() {
    assert!(
      is_excluded("hardware-qemu.ini"),
      "it stores absolute paths into the SOURCE .avd, plus avd.name and avd.id"
    );
    assert!(is_excluded("emu-launch-params.txt"));
    assert!(is_excluded("emulator-user.ini"));
    assert!(is_excluded("tmpAdbCmds"));
    assert!(is_excluded("config.ini.emufleet-tmp"));
  }

  /// Everything that carries the user's actual device state must survive.
  #[test]
  fn the_files_that_hold_the_users_data_are_copied() {
    for name in [
      "config.ini",
      "userdata-qemu.img",
      "userdata-qemu.img.qcow2",
      "cache.img",
      "cache.img.qcow2",
      "sdcard.img",
      "encryptionkey.img",
      "snapshots",
      "data",
      "AVD.conf",
      "version_num.cache",
      "modem_simulator",
    ] {
      assert!(!is_excluded(name), "{name} must be part of a clone");
    }
  }

  // -- pure: planning --------------------------------------------------------

  #[test]
  fn the_plan_names_a_new_avd_and_a_pointer_beside_it() {
    let plan = plan(Path::new("/devices"), "emufleet_source", "new-uuid");
    assert_eq!(plan.new_avd_name, "emufleet_new-uuid");
    assert_eq!(plan.source_dir, Path::new("/devices/emufleet_source.avd"));
    assert_eq!(
      plan.source_pointer,
      Path::new("/devices/emufleet_source.ini")
    );
    assert_eq!(plan.target_dir, Path::new("/devices/emufleet_new-uuid.avd"));
    assert_eq!(
      plan.target_pointer,
      Path::new("/devices/emufleet_new-uuid.ini")
    );
  }

  #[test]
  fn a_clone_gets_a_name_that_is_not_already_in_the_catalog() {
    assert_eq!(default_display_name("My Pixel", &[]), "Copy of My Pixel");
    let taken = vec!["Copy of My Pixel".to_string()];
    assert_eq!(
      default_display_name("My Pixel", &taken),
      "Copy of My Pixel (2)"
    );
    let taken = vec![
      "Copy of My Pixel".to_string(),
      "Copy of My Pixel (2)".to_string(),
      "Copy of My Pixel (3)".to_string(),
    ];
    assert_eq!(
      default_display_name("My Pixel", &taken),
      "Copy of My Pixel (4)"
    );
  }

  #[test]
  fn a_name_that_would_corrupt_config_ini_is_refused_before_anything_is_copied() {
    let error = validate_display_name("Pixel\nAvdId=stolen").expect_err("must refuse");
    assert!(error.message.contains("control character"), "{error}");
    assert!(validate_display_name("   ").is_err(), "a blank name");
    assert!(validate_display_name(&"x".repeat(101)).is_err(), "too long");
    assert_eq!(
      validate_display_name("  My Clone  ").expect("ok"),
      "My Clone",
      "the name is trimmed, not rejected, for surrounding blanks"
    );
  }

  // -- pure: percent ---------------------------------------------------------

  #[test]
  fn progress_never_claims_completion_while_bytes_remain() {
    assert_eq!(percent(0, 100), 0);
    assert_eq!(percent(50, 100), 50);
    assert_eq!(percent(100, 100), 100);
    assert_eq!(
      percent(u64::MAX - 1, u64::MAX),
      99,
      "rounding must not reach 100 before the last byte lands"
    );
    assert_eq!(percent(0, 0), 100, "an empty source is fully copied");
    assert_eq!(percent(10, 5), 100, "an over-count is clamped, not wrapped");
  }

  /// The bar must not lie at the two moments a user is most likely watching it:
  /// while the source is still being measured, and when the copy has just
  /// failed.
  #[test]
  fn a_phase_that_did_not_finish_never_reports_a_hundred_percent() {
    let none = CopyTotals::default();
    let half = CopyTotals {
      files: 1,
      bytes: 50,
    };
    let all = CopyTotals {
      files: 2,
      bytes: 100,
    };

    assert_eq!(
      phase_percent(ClonePhase::Measuring, none, none),
      0,
      "nothing has been counted yet"
    );
    assert_eq!(phase_percent(ClonePhase::Copying, half, all), 50);
    assert_eq!(phase_percent(ClonePhase::Finishing, all, all), 100);
    assert_eq!(phase_percent(ClonePhase::Done, none, none), 100);
    assert_eq!(
      phase_percent(ClonePhase::Failed, none, none),
      0,
      "a failure with nothing measured must not read as a finished copy"
    );
    assert_eq!(
      phase_percent(ClonePhase::Cancelled, all, all),
      99,
      "a cancel on the last byte still did not finish"
    );
    assert_eq!(phase_percent(ClonePhase::Failed, half, all), 50);
  }

  // -- pure: config rewrite --------------------------------------------------

  #[test]
  fn the_clone_takes_the_new_identity_and_keeps_every_other_key() {
    let out = rewrite_config_body(CONFIG, "emufleet_clone", "My Clone").expect("rewrite");
    assert!(out.contains("AvdId=emufleet_clone"), "{out}");
    assert!(out.contains("avd.ini.displayname=My Clone"), "{out}");
    assert!(!out.contains("emufleet_source"), "{out}");
    // Everything the app does not own survives byte for byte, spacing included.
    assert!(out.contains("# left behind by the emulator"), "{out}");
    assert!(out.contains("hw.device.hash2=MD5:b5808f7769fd026afce59cb3aa3bb46c"));
    assert!(
      out.contains("hw.lcd.height = 2424"),
      "spacing preserved: {out}"
    );
    assert!(out.contains("disk.dataPartition.size=32G"), "{out}");
    assert!(out.contains("PlayStore.enabled=true"), "{out}");
    assert!(out.contains("target=android-36"), "{out}");
  }

  #[test]
  fn a_crlf_config_stays_crlf() {
    let crlf = CONFIG.replace('\n', "\r\n");
    let out = rewrite_config_body(&crlf, "emufleet_clone", "My Clone").expect("rewrite");
    assert!(out.contains("AvdId=emufleet_clone\r\n"), "{out:?}");
    assert!(!out.contains("AvdId=emufleet_clone\n\r"), "{out:?}");
  }

  #[test]
  fn a_config_missing_the_identity_keys_gets_them_appended() {
    let out =
      rewrite_config_body("hw.ramSize=4096\n", "emufleet_clone", "My Clone").expect("rewrite");
    assert!(out.contains("hw.ramSize=4096"), "{out}");
    assert!(out.contains("AvdId=emufleet_clone"), "{out}");
    assert!(out.contains("avd.ini.displayname=My Clone"), "{out}");
  }

  // -- pure: pointer rewrite -------------------------------------------------

  /// The single most important line in the whole clone. A copied pointer whose
  /// `path=` still names the source boots the SOURCE AVD, and two emulators
  /// then fight over one directory.
  #[test]
  fn the_pointer_path_is_repointed_at_the_new_directory() {
    let out = rewrite_pointer_body(POINTER, "/devices/emufleet_clone.avd", "emufleet_clone")
      .expect("rewrite");
    assert!(out.contains("path=/devices/emufleet_clone.avd"), "{out}");
    assert!(out.contains("path.rel=emufleet_clone.avd"), "{out}");
    assert!(
      !out.contains("Pixel_9a_2"),
      "no trace of the source may remain: {out}"
    );
    assert!(
      out.contains("target=android-36"),
      "the target is kept: {out}"
    );
    assert!(out.contains("avd.ini.encoding=UTF-8"), "{out}");
  }

  #[test]
  fn a_missing_pointer_is_written_from_scratch() {
    let body = fallback_pointer_body(
      "/devices/emufleet_clone.avd",
      "emufleet_clone",
      "android-36",
    );
    assert!(body.contains("avd.ini.encoding=UTF-8"), "{body}");
    assert!(body.contains("path=/devices/emufleet_clone.avd"), "{body}");
    assert!(body.contains("path.rel=emufleet_clone.avd"), "{body}");
    assert!(body.contains("target=android-36"), "{body}");
    let unknown = fallback_pointer_body("/d/x.avd", "x", "");
    assert!(!unknown.contains("target="), "no target line when unknown");
  }

  // -- filesystem ------------------------------------------------------------

  /// Builds the layout `avd_manager::create_avd` produces plus the runtime
  /// files a booted emulator leaves, so the copy is exercised against the real
  /// shape.
  fn make_source(devices: &Path) -> PathBuf {
    let dir = devices.join("emufleet_source.avd");
    fs::create_dir_all(dir.join("snapshots/default_boot")).expect("mkdir");
    fs::write(dir.join("config.ini"), CONFIG).expect("config");
    fs::write(dir.join("userdata-qemu.img"), vec![7u8; 200_000]).expect("userdata");
    fs::write(dir.join("snapshots/default_boot/ram.bin"), vec![1u8; 4096]).expect("snap");
    fs::write(dir.join("hardware-qemu.ini"), "avd.name = source\n").expect("hw");
    fs::write(dir.join("hardware-qemu.ini.lock"), b"33302\0").expect("lock");
    fs::write(dir.join("multiinstance.lock"), b"").expect("lock");
    fs::write(dir.join("emu-launch-params.txt"), "-ports\n5554,5555\n").expect("params");
    fs::write(devices.join("emufleet_source.ini"), POINTER).expect("pointer");
    dir
  }

  fn quiet_copy(source: &Path, target: &Path) -> Result<CopyTotals, FleetError> {
    let totals = measure(source)?;
    let mut nothing = |_: u64, _: u64, _: &str| {};
    let never = || false;
    copy_tree(
      source,
      target,
      &mut CopyOptions {
        totals,
        on_progress: &mut nothing,
        is_cancelled: &never,
      },
    )
  }

  #[test]
  fn measure_counts_only_what_will_be_copied() {
    let devices = TempDir::new().expect("tempdir");
    let source = make_source(devices.path());
    let totals = measure(&source).expect("measure");
    assert_eq!(
      totals.files, 3,
      "config.ini, userdata-qemu.img and the snapshot file; nothing excluded"
    );
    assert_eq!(
      totals.bytes,
      CONFIG.len() as u64 + 200_000 + 4096,
      "the excluded files must not inflate the total, or the bar never reaches 100"
    );
  }

  #[test]
  fn a_copy_reproduces_the_data_and_drops_the_locks() {
    let devices = TempDir::new().expect("tempdir");
    let source = make_source(devices.path());
    let target = devices.path().join("emufleet_clone.avd");
    let copied = quiet_copy(&source, &target).expect("copy");

    assert_eq!(copied.files, 3);
    assert_eq!(
      fs::read(target.join("userdata-qemu.img")).expect("read"),
      vec![7u8; 200_000],
      "the user's data must be byte identical"
    );
    assert!(
      target.join("snapshots/default_boot/ram.bin").exists(),
      "nested directories are copied"
    );
    for skipped in [
      "hardware-qemu.ini.lock",
      "multiinstance.lock",
      "hardware-qemu.ini",
      "emu-launch-params.txt",
    ] {
      assert!(
        !target.join(skipped).exists(),
        "{skipped} must not be in the clone"
      );
    }
  }

  #[test]
  fn progress_is_reported_and_reaches_the_measured_total() {
    let devices = TempDir::new().expect("tempdir");
    let source = make_source(devices.path());
    let target = devices.path().join("emufleet_clone.avd");
    let totals = measure(&source).expect("measure");

    let mut ticks: Vec<(u64, u64)> = Vec::new();
    let never = || false;
    let mut record = |bytes: u64, files: u64, _: &str| ticks.push((bytes, files));
    copy_tree(
      &source,
      &target,
      &mut CopyOptions {
        totals,
        on_progress: &mut record,
        is_cancelled: &never,
      },
    )
    .expect("copy");

    assert!(!ticks.is_empty(), "a multi-file copy must report progress");
    let (last_bytes, last_files) = *ticks.last().expect("a tick");
    assert_eq!(last_bytes, totals.bytes);
    assert_eq!(last_files, totals.files);
    assert!(
      ticks.windows(2).all(|w| w[0].0 <= w[1].0),
      "copied bytes must never go backwards"
    );
  }

  /// A cancelled clone must leave nothing behind. Several gigabytes the user
  /// cannot see and the app has no record for is the worst outcome here.
  #[test]
  fn a_cancelled_copy_removes_the_partial_directory() {
    let devices = TempDir::new().expect("tempdir");
    let source = make_source(devices.path());
    let target = devices.path().join("emufleet_clone.avd");
    let totals = measure(&source).expect("measure");

    let mut nothing = |_: u64, _: u64, _: &str| {};
    let always = || true;
    let error = copy_tree(
      &source,
      &target,
      &mut CopyOptions {
        totals,
        on_progress: &mut nothing,
        is_cancelled: &always,
      },
    )
    .expect_err("cancelled");

    assert!(error.is_cancelled(), "{error}");
    assert!(
      !target.exists(),
      "a cancelled clone must not leave a partial AVD on disk"
    );
  }

  /// A short copy reported as a success is a clone the user will find broken
  /// weeks later. Deleting a file between the measure and the copy stands in
  /// for the emulator writing to the AVD mid-clone.
  #[test]
  fn a_source_that_shrinks_mid_copy_is_reported_rather_than_silently_short() {
    let devices = TempDir::new().expect("tempdir");
    let source = make_source(devices.path());
    let target = devices.path().join("emufleet_clone.avd");
    let totals = measure(&source).expect("measure");
    fs::remove_file(source.join("userdata-qemu.img")).expect("remove");

    let mut nothing = |_: u64, _: u64, _: &str| {};
    let never = || false;
    let error = copy_tree(
      &source,
      &target,
      &mut CopyOptions {
        totals,
        on_progress: &mut nothing,
        is_cancelled: &never,
      },
    )
    .expect_err("a short copy must not read as a success");
    assert!(
      error.message.contains("changed while it was being copied"),
      "{error}"
    );
    assert!(!target.exists(), "the partial clone must be cleaned up");
  }

  #[test]
  fn a_copy_from_a_missing_source_fails_without_leaving_a_target() {
    let devices = TempDir::new().expect("tempdir");
    let target = devices.path().join("emufleet_clone.avd");
    let error = quiet_copy(&devices.path().join("nope.avd"), &target).expect_err("no source");
    assert_eq!(error.kind, super::super::FleetErrorKind::Io);
    assert!(!target.exists());
  }

  #[test]
  fn the_finished_clone_is_repointed_and_unlocked() {
    let devices = TempDir::new().expect("tempdir");
    let source = make_source(devices.path());
    let clone_plan = plan(devices.path(), "emufleet_source", "new-uuid");
    quiet_copy(&source, &clone_plan.target_dir).expect("copy");
    // Something the copy could not have skipped: a lock added after the fact.
    fs::write(clone_plan.target_dir.join("multiinstance.lock"), b"").expect("lock");

    rewrite_config(&clone_plan.target_dir, &clone_plan.new_avd_name, "My Clone").expect("config");
    write_pointer(&clone_plan, "android-36").expect("pointer");
    let removed = purge_locks(&clone_plan.target_dir);

    assert_eq!(removed.len(), 1, "the late lock is swept: {removed:?}");
    let config = fs::read_to_string(clone_plan.target_dir.join("config.ini")).expect("read");
    assert!(config.contains("AvdId=emufleet_new-uuid"), "{config}");
    assert!(config.contains("avd.ini.displayname=My Clone"), "{config}");

    let pointer = fs::read_to_string(&clone_plan.target_pointer).expect("read");
    assert!(
      pointer.contains(&format!("path={}", clone_plan.target_dir.display())),
      "{pointer}"
    );
    assert!(
      pointer.contains("path.rel=emufleet_new-uuid.avd"),
      "{pointer}"
    );
    assert!(
      !clone_plan.target_dir.join("multiinstance.lock").exists(),
      "a clone that keeps a lock refuses to boot"
    );
    assert!(
      !devices
        .path()
        .join("emufleet_new-uuid.ini.emufleet-tmp")
        .exists(),
      "the atomic write must rename its temp file away"
    );
  }

  #[test]
  fn a_source_without_a_pointer_still_produces_one() {
    let devices = TempDir::new().expect("tempdir");
    let source = make_source(devices.path());
    fs::remove_file(devices.path().join("emufleet_source.ini")).expect("remove pointer");
    let clone_plan = plan(devices.path(), "emufleet_source", "new-uuid");
    quiet_copy(&source, &clone_plan.target_dir).expect("copy");

    write_pointer(&clone_plan, "android-34").expect("pointer");
    let pointer = fs::read_to_string(&clone_plan.target_pointer).expect("read");
    assert!(pointer.contains("target=android-34"), "{pointer}");
    assert!(
      pointer.contains("path.rel=emufleet_new-uuid.avd"),
      "{pointer}"
    );
  }

  #[test]
  fn purging_locks_on_a_clean_directory_is_a_no_op() {
    let dir = TempDir::new().expect("tempdir");
    assert!(purge_locks(dir.path()).is_empty());
  }

  /// The shape `src/types/fleet.ts` mirrors.
  #[test]
  fn progress_serialises_with_the_field_names_the_frontend_expects() {
    let progress = CloneProgress {
      source_device_id: "a".to_string(),
      new_device_id: "b".to_string(),
      phase: ClonePhase::Copying,
      copied_bytes: 512,
      total_bytes: 1024,
      copied_files: 1,
      total_files: 4,
      percent: 50,
      current_file: Some("userdata-qemu.img.qcow2".to_string()),
      message: None,
    };
    let json = serde_json::to_value(&progress).expect("serialise");
    assert_eq!(json["sourceDeviceId"], "a");
    assert_eq!(json["newDeviceId"], "b");
    assert_eq!(json["phase"], "copying");
    assert_eq!(json["copiedBytes"], 512);
    assert_eq!(json["totalBytes"], 1024);
    assert_eq!(json["copiedFiles"], 1);
    assert_eq!(json["totalFiles"], 4);
    assert_eq!(json["percent"], 50);
    assert_eq!(json["currentFile"], "userdata-qemu.img.qcow2");
    assert!(json["message"].is_null());

    for (phase, name) in [
      (ClonePhase::Measuring, "measuring"),
      (ClonePhase::Copying, "copying"),
      (ClonePhase::Finishing, "finishing"),
      (ClonePhase::Done, "done"),
      (ClonePhase::Cancelled, "cancelled"),
      (ClonePhase::Failed, "failed"),
    ] {
      assert_eq!(serde_json::to_value(phase).expect("serialise"), name);
    }
  }

  // -- cancellation ----------------------------------------------------------

  #[test]
  fn a_clone_registers_cancels_and_ends() {
    let id = "fleet-clone-test-source";
    let token = begin(id).expect("begin");
    assert!(!token.is_cancelled());
    assert!(in_flight().contains(&id.to_string()));

    assert!(
      begin(id).is_err(),
      "one source cannot be cloned twice at once"
    );

    assert!(cancel(id));
    assert!(token.is_cancelled(), "the running copy must see the cancel");

    end(id);
    assert!(!in_flight().contains(&id.to_string()));
    assert!(!cancel(id), "cancelling a finished clone reports honestly");
  }

  /// A copy keeps every byte, and on a file system with holes a run of zeros
  /// takes no space.
  #[test]
  fn the_sparse_copy_keeps_the_bytes_and_the_length() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let source = dir.path().join("disk.img");
    let mut body = vec![0u8; 3 * super::SPARSE_BLOCK];
    body[10] = 7;
    body.extend(vec![0u8; super::SPARSE_BLOCK + 5]);
    std::fs::write(&source, &body).expect("write");
    let target = dir.path().join("copy.img");
    let mut buffer = vec![0u8; super::COPY_CHUNK];
    let mut done = CopyTotals::default();
    let mut options = CopyOptions {
      totals: CopyTotals::default(),
      on_progress: &mut |_, _, _| {},
      is_cancelled: &|| false,
    };
    super::copy_sparse(
      &source,
      &target,
      &mut buffer,
      &mut done,
      "disk.img",
      &mut options,
    )
    .expect("copy");
    assert_eq!(std::fs::read(&target).expect("read"), body);
    assert_eq!(done.bytes, body.len() as u64);
  }

  #[test]
  fn a_copied_snapshot_names_the_clone_not_the_source() {
    let temp = tempfile::tempdir().expect("tempdir");
    let source = temp.path().join("emufleet_a.avd");
    let target = temp.path().join("emufleet_b.avd");
    let snapshot = target.join("snapshots").join("signed-in");
    std::fs::create_dir_all(&snapshot).expect("mkdir");
    std::fs::write(
      snapshot.join("hardware.ini"),
      format!(
        "avd.name = emufleet_a\navd.id = emufleet_a\ndisk.dataPartition.path = {}/userdata-qemu.img\n",
        source.display()
      ),
    )
    .expect("write");
    assert_eq!(
      super::move_snapshot_configs(&target, &source, "emufleet_b").expect("move"),
      1
    );
    let body = std::fs::read_to_string(snapshot.join("hardware.ini")).expect("read");
    assert!(body.contains("avd.name = emufleet_b"), "{body}");
    assert!(
      body.contains(&format!("{}/userdata-qemu.img", target.display())),
      "{body}"
    );
  }
}
