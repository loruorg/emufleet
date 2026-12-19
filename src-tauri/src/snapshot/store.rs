//! Reading snapshots, from both places they can be read.
//!
//! A running device can be asked over the console. A stopped one cannot, and
//! that is the common case — a user opens the snapshot list precisely because
//! they want to pick what the *next* start boots from. So the AVD's own
//! `snapshots/` directory is the primary source and the console is the
//! enrichment, not the other way round.
//!
//! # The on-disk layout, verified
//!
//! Confirmed on all three AVDs in `~/.android/avd` on this machine:
//!
//! ```text
//! <avd>.avd/snapshots/<name>/
//!     snapshot.pb        metadata (protobuf)
//!     ram.bin            the saved RAM image, the bulk of the size
//!     hardware.ini       the hardware config the snapshot was taken under
//!     textures.bin
//!     compatible.pb
//!     screenshot.png     a real PNG of the screen at save time
//! ```
//!
//! `screenshot.png` is genuinely useful: it is a thumbnail of the exact state a
//! checkpoint restores, which is the difference between a list of names and a
//! list a user can actually choose from.

use super::{QUICKBOOT_SNAPSHOT, SnapshotError};
use crate::avd::ini::IniFile;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Where a snapshot was seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SnapshotSource {
  /// Found in the AVD's `snapshots/` directory. Works while the device is off.
  Disk,
  /// Reported by the running emulator's `avd snapshot list`.
  Console,
  /// Both agreed.
  Both,
}

/// One snapshot, as shown to a user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
  pub name: String,
  /// True for the Quick Boot snapshot, which the UI presents as a state rather
  /// than as a checkpoint the user made and can rename.
  pub is_quickboot: bool,
  pub source: SnapshotSource,
  /// Total bytes of the snapshot directory. Exact, and `None` when only the
  /// console saw it.
  pub size_bytes: Option<u64>,
  /// When the snapshot was taken, RFC 3339. Read from `snapshot.pb`, falling
  /// back to the directory's own modification time.
  pub created_at: Option<String>,
  /// The emulator's own rounded "VM SIZE" column, when the console listed it.
  /// Approximate by construction — prefer `size_bytes`.
  pub vm_size_bytes: Option<u64>,
  /// How long the guest had been running when the snapshot was taken, as the
  /// console reports it (`10:02:24.002`).
  pub vm_clock: Option<String>,
  /// Absolute path to `screenshot.png`, when the file is there.
  pub screenshot_path: Option<String>,
  /// Whether `ram.bin` — the saved memory the whole snapshot exists for — is
  /// actually on disk. `Some(false)` means the directory is there but nothing
  /// can be restored from it; `None` means only the console reported this
  /// snapshot, so there was no directory to look in.
  ///
  /// This is not redundant with the console's list, and this machine is the
  /// proof. `Pixel_9a_2.avd/snapshots/default_boot` holds `compatible.pb`,
  /// `hardware.ini`, `screenshot.png` and `snapshot.pb` — and no `ram.bin` —
  /// while the running emulator's `avd snapshot list` still prints it as
  /// `default_boot ... 68M 2026-04-15 23:06:17`. A UI that trusted the console's
  /// list would have offered "restore" on a snapshot with no memory in it.
  pub has_ram: Option<bool>,
  /// Whether the disk overlays hold this snapshot's disk part. `Some(false)`
  /// means it cannot load. `None` when the overlays could not be read.
  pub has_disk_state: Option<bool>,
  /// The device state stored in the disk overlays, which the directory size
  /// does not count.
  pub disk_state_bytes: Option<u64>,
}

/// A snapshot the running emulator vouches for but that has no directory to
/// read yet. Everything the disk would have supplied stays `None`, including
/// `has_ram`: unknown, not false.
pub fn from_console_only(name: &str) -> Snapshot {
  Snapshot::named(name.to_string(), SnapshotSource::Console)
}

impl Snapshot {
  fn named(name: String, source: SnapshotSource) -> Self {
    Self {
      is_quickboot: name == QUICKBOOT_SNAPSHOT,
      name,
      source,
      size_bytes: None,
      created_at: None,
      vm_size_bytes: None,
      vm_clock: None,
      screenshot_path: None,
      has_ram: None,
      has_disk_state: None,
      disk_state_bytes: None,
    }
  }

  /// True when the snapshot can load: its RAM and its disk part are there, as
  /// far as is known.
  pub fn loadable(&self) -> bool {
    self.has_ram != Some(false) && self.has_disk_state != Some(false)
  }
}

/// Add what the disk overlays know to each snapshot. Pure.
///
/// A table with no overlays proves nothing (an AVD that never booted, or
/// another layout), so it leaves every snapshot unknown.
pub fn apply_disk_table(snapshots: &mut [Snapshot], table: &super::qcow2::DiskTable) {
  if !table.has_overlays() {
    return;
  }
  for snapshot in snapshots {
    snapshot.has_disk_state = Some(table.holds(&snapshot.name));
    snapshot.disk_state_bytes = Some(table.vm_state_bytes(&snapshot.name));
  }
}

// ---------------------------------------------------------------------------
// Locating the AVD
// ---------------------------------------------------------------------------

/// Read the content directory out of an AVD pointer `.ini`.
///
/// # Why this is not `<name>.avd`
///
/// On this machine `~/.android/avd/Pixel_9a.ini` contains
/// `path=/Users/user/.android/avd/Pixel_9a_2.avd`, and the running emulator
/// agrees: `avd name` answers `Pixel_9a` while `avd snapshotspath` answers
/// `/Users/user/.android/avd/Pixel_9a_2.avd/snapshots`. The AVD's name and its
/// directory are independent. Concatenating `<name>.avd` would list, resize and
/// delete a *different* AVD's snapshots — silently, and with no error anywhere.
pub fn avd_dir_from_pointer(body: &str) -> Option<PathBuf> {
  let path = IniFile::parse(body).get("path")?.trim().to_string();
  if path.is_empty() {
    return None;
  }
  Some(PathBuf::from(path))
}

/// Find an AVD's content directory.
///
/// Prefers the `path=` recorded in `<devices_dir>/<name>.ini`, which is
/// authoritative, and falls back to `<devices_dir>/<name>.avd` when there is no
/// pointer file — which is the layout EmuFleet's own `avd_manager` writes, so
/// the fallback is the normal path for devices this app created.
pub fn resolve_avd_dir(devices_dir: &Path, avd_name: &str) -> PathBuf {
  let pointer = devices_dir.join(format!("{avd_name}.ini"));
  if let Ok(body) = std::fs::read_to_string(&pointer)
    && let Some(dir) = avd_dir_from_pointer(&body)
    && dir.is_dir()
  {
    return dir;
  }
  devices_dir.join(format!("{avd_name}.avd"))
}

/// The name of an AVD's snapshot folder.
pub const SNAPSHOTS_DIR: &str = "snapshots";

/// The directory holding an AVD's snapshots.
pub fn snapshots_dir(avd_dir: &Path) -> PathBuf {
  avd_dir.join(SNAPSHOTS_DIR)
}

// ---------------------------------------------------------------------------
// snapshot.pb
// ---------------------------------------------------------------------------

/// The two top-level fields of `snapshot.pb` this module reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SnapshotPb {
  /// Field 1. A constant across every snapshot on this machine (`84082`),
  /// so it reads as a format or emulator-build version.
  pub version: Option<u64>,
  /// Field 2. Unix seconds, when it is in a plausible range.
  pub created_unix: Option<u64>,
}

/// Earliest timestamp treated as real: 2010-01-01. Anything before this is a
/// misread field, not a snapshot.
const PLAUSIBLE_FROM: u64 = 1_262_304_000;
/// Latest timestamp treated as real: 2100-01-01. A fixed bound rather than
/// "now" keeps this function pure and its tests independent of the clock.
const PLAUSIBLE_UNTIL: u64 = 4_102_444_800;

/// Read one protobuf varint.
fn read_varint(bytes: &[u8], at: &mut usize) -> Option<u64> {
  let mut result: u64 = 0;
  let mut shift = 0u32;
  loop {
    let byte = *bytes.get(*at)?;
    *at += 1;
    // A varint is at most ten bytes; more than that is corrupt, and shifting
    // past 63 would panic in debug and wrap in release.
    if shift >= 64 {
      return None;
    }
    result |= u64::from(byte & 0x7f) << shift;
    if byte & 0x80 == 0 {
      return Some(result);
    }
    shift += 7;
  }
}

/// Parse the header of `snapshot.pb`.
///
/// # Status: reverse-engineered, not read from a schema
///
/// The emulator ships no `.proto` for this file, so the field numbering below
/// was derived from the bytes and then cross-checked against an independent
/// source rather than assumed. On the three snapshots on this machine field 1
/// is the constant `84082` and field 2 decodes to:
///
/// | AVD            | field 2      | as a date            | directory mtime |
/// |----------------|--------------|----------------------|-----------------|
/// | `Pixel_9a_2`   | `1776279987` | 2026-04-15 23:06:27  | Apr 15 23:06    |
/// | `Pixel_9a`     | `1773239253` | 2026-03-11 18:27:33  | Mar 11 18:27    |
/// | `Medium_Phone` | `1761206442` | 2025-10-23 12:00:42  | Oct 23          |
///
/// The independent check: the running emulator's own `avd snapshot list` printed
/// `2026-04-15 23:06:17` for `Pixel_9a_2`'s `default_boot`, ten seconds under
/// the decoded value — consistent with the console reporting when the save
/// began and the file recording when it finished, for a 68 MB RAM image.
///
/// Because the numbering is inferred, every value is range-checked and the
/// caller falls back to the directory's modification time rather than showing a
/// wrong date. This function is deliberately total: it never fails, it just
/// stops believing the bytes.
pub fn parse_snapshot_pb(bytes: &[u8]) -> SnapshotPb {
  let mut out = SnapshotPb::default();
  let mut at = 0usize;
  // Only the header is interesting and the rest is a long repeated list of
  // image paths; stop early rather than walk a megabyte of it.
  for _ in 0..16 {
    let Some(tag) = read_varint(bytes, &mut at) else {
      break;
    };
    let field = tag >> 3;
    let wire = tag & 7;
    match wire {
      0 => {
        let Some(value) = read_varint(bytes, &mut at) else {
          break;
        };
        match field {
          1 => out.version = Some(value),
          // The guard is the range check: a field 2 outside it means the
          // inferred numbering is wrong for this file, so nothing is recorded.
          2 if (PLAUSIBLE_FROM..=PLAUSIBLE_UNTIL).contains(&value) => {
            out.created_unix = Some(value);
          }
          _ => {}
        }
      }
      // Length-delimited: skip the payload.
      2 => {
        let Some(len) = read_varint(bytes, &mut at) else {
          break;
        };
        let Ok(len) = usize::try_from(len) else {
          break;
        };
        match at.checked_add(len) {
          Some(next) if next <= bytes.len() => at = next,
          _ => break,
        }
      }
      5 => at += 4,
      1 => at += 8,
      // Groups (3, 4) are not produced by any modern protobuf writer, and an
      // unknown wire type means we have lost sync.
      _ => break,
    }
    if at >= bytes.len() {
      break;
    }
  }
  out
}

/// Unix seconds as an RFC 3339 string, matching `Device::created_at`.
fn rfc3339(unix: u64) -> Option<String> {
  let seconds = i64::try_from(unix).ok()?;
  chrono::DateTime::from_timestamp(seconds, 0).map(|t| t.to_rfc3339())
}

// ---------------------------------------------------------------------------
// The console's table
// ---------------------------------------------------------------------------

/// One row of `avd snapshot list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleRow {
  pub name: String,
  pub vm_size_bytes: Option<u64>,
  pub date: Option<String>,
  pub vm_clock: Option<String>,
}

/// Parse the emulator's rounded size column (`68M`, `1.5G`).
///
/// QEMU prints these with 1024-based units, so `68M` is 68 MiB. The value is
/// rounded before it is printed, so it is only ever an estimate; the exact
/// figure comes from the directory on disk.
pub fn parse_vm_size(value: &str) -> Option<u64> {
  let value = value.trim();
  if value.is_empty() {
    return None;
  }
  let (digits, multiplier) = match value.as_bytes()[value.len() - 1] {
    b'K' | b'k' => (&value[..value.len() - 1], 1024u64),
    b'M' | b'm' => (&value[..value.len() - 1], 1024 * 1024),
    b'G' | b'g' => (&value[..value.len() - 1], 1024 * 1024 * 1024),
    b'T' | b't' => (&value[..value.len() - 1], 1024u64.pow(4)),
    b'B' | b'b' => (&value[..value.len() - 1], 1),
    _ => (value, 1),
  };
  // Integer arithmetic throughout: a float round trip would lose precision on
  // terabyte values, and `parse::<u64>` is also what rejects a negative size.
  let digits = digits.trim();
  let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
  let mut total = whole.parse::<u64>().ok()?.checked_mul(multiplier)?;
  if !fraction.is_empty() {
    if !fraction.bytes().all(|b| b.is_ascii_digit()) {
      return None;
    }
    let scale = 10u64.checked_pow(u32::try_from(fraction.len()).ok()?)?;
    let part = multiplier.checked_mul(fraction.parse::<u64>().ok()?)? / scale;
    total = total.checked_add(part)?;
  }
  Some(total)
}

/// True for `YYYY-MM-DD`.
fn looks_like_a_date(token: &str) -> bool {
  let bytes = token.as_bytes();
  bytes.len() == 10
    && bytes[4] == b'-'
    && bytes[7] == b'-'
    && bytes
      .iter()
      .enumerate()
      .all(|(i, b)| matches!(i, 4 | 7) || b.is_ascii_digit())
}

/// Parse `avd snapshot list`.
///
/// # The real output
///
/// Captured from a live emulator on this machine
/// (`adb -s emulator-5554 emu avd snapshot list`):
///
/// ```text
/// List of snapshots present on all disks:
/// ID        TAG                 VM SIZE                DATE       VM CLOCK
/// --        default_boot            68M 2026-04-15 23:06:17   10:02:24.002
/// OK
/// ```
///
/// The snapshot's name is the **TAG** column, not `ID`; `ID` is QEMU's own
/// numeric slot and the emulator leaves it as `--`.
///
/// The columns are padded but not reliably aligned — `VM SIZE` is right-aligned
/// into a field whose width depends on the value — so this anchors on the
/// `YYYY-MM-DD` token and works outwards instead of slicing at fixed offsets.
/// That also lets a name containing a space survive, which fixed-width column
/// splitting would not.
pub fn parse_console_list(text: &str) -> Vec<ConsoleRow> {
  let mut rows = Vec::new();
  let mut past_header = false;
  for line in text.lines() {
    let line = line.trim_end();
    let trimmed = line.trim();
    if trimmed.is_empty() {
      continue;
    }
    if !past_header {
      // The header row is the one naming the columns.
      if trimmed.starts_with("ID") && trimmed.contains("TAG") {
        past_header = true;
      }
      continue;
    }
    // The console's own framing, if the caller passed the raw reply through.
    if trimmed == "OK" || trimmed.starts_with("KO:") {
      break;
    }
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens.len() < 2 {
      continue;
    }
    let date_at = tokens.iter().position(|t| looks_like_a_date(t));
    match date_at {
      // ID, TAG.., VM SIZE, DATE, TIME, VM CLOCK
      Some(index) if index >= 3 => {
        let name = tokens[1..index - 1].join(" ");
        if name.is_empty() {
          continue;
        }
        let date = tokens
          .get(index + 1)
          .map(|time| format!("{} {time}", tokens[index]));
        rows.push(ConsoleRow {
          name,
          vm_size_bytes: parse_vm_size(tokens[index - 1]),
          date,
          vm_clock: tokens.get(index + 2).map(|s| (*s).to_string()),
        });
      }
      // No usable date column: still report the snapshot, with no metadata,
      // rather than dropping a row a user can see in their own emulator.
      _ => rows.push(ConsoleRow {
        name: tokens[1].to_string(),
        vm_size_bytes: None,
        date: None,
        vm_clock: None,
      }),
    }
  }
  rows
}

// ---------------------------------------------------------------------------
// Merging
// ---------------------------------------------------------------------------

/// Combine what the disk knows with what a running console reported.
///
/// The disk wins on size and date because it measures rather than rounds. The
/// console contributes the guest clock, and above all it contributes existence:
/// a snapshot the console lists but the directory does not is still shown, so a
/// user is never told something is missing that their emulator can see.
///
/// The result is sorted with Quick Boot first, then by name, so the list does
/// not reorder itself between a stopped and a running device.
pub fn merge(disk: Vec<Snapshot>, console: &[ConsoleRow]) -> Vec<Snapshot> {
  let mut merged = disk;
  for row in console {
    match merged.iter_mut().find(|s| s.name == row.name) {
      Some(existing) => {
        existing.source = SnapshotSource::Both;
        existing.vm_size_bytes = row.vm_size_bytes;
        existing.vm_clock.clone_from(&row.vm_clock);
      }
      None => {
        let mut only = Snapshot::named(row.name.clone(), SnapshotSource::Console);
        only.vm_size_bytes = row.vm_size_bytes;
        only.vm_clock.clone_from(&row.vm_clock);
        only.created_at.clone_from(&row.date);
        // `has_ram` stays `None`. Being in the console's table is *not*
        // evidence that a snapshot is restorable — on this machine the console
        // lists a `default_boot` whose `ram.bin` does not exist — and there is
        // no directory here to check, so the honest answer is "unknown".
        merged.push(only);
      }
    }
  }
  merged.sort_by(|a, b| {
    b.is_quickboot
      .cmp(&a.is_quickboot)
      .then_with(|| a.name.cmp(&b.name))
  });
  merged
}

// ---------------------------------------------------------------------------
// IO
// ---------------------------------------------------------------------------

/// Total bytes under a directory. Symlinks are not followed, and an unreadable
/// entry contributes zero rather than aborting the walk: a size is a hint, and
/// failing the whole listing over one permission error would be worse.
fn directory_size(dir: &Path) -> u64 {
  let Ok(entries) = std::fs::read_dir(dir) else {
    return 0;
  };
  let mut total = 0u64;
  for entry in entries.flatten() {
    let Ok(meta) = entry.metadata() else { continue };
    if meta.is_dir() {
      total = total.saturating_add(directory_size(&entry.path()));
    } else if meta.is_file() {
      total = total.saturating_add(meta.len());
    }
  }
  total
}

/// Read one snapshot directory.
pub fn read_one(dir: &Path, name: &str) -> Snapshot {
  let mut snapshot = Snapshot::named(name.to_string(), SnapshotSource::Disk);
  snapshot.size_bytes = Some(directory_size(dir));
  snapshot.has_ram = Some(dir.join("ram.bin").is_file());

  let screenshot = dir.join("screenshot.png");
  if screenshot.is_file() {
    snapshot.screenshot_path = Some(screenshot.to_string_lossy().into_owned());
  }

  snapshot.created_at = std::fs::read(dir.join("snapshot.pb"))
    .ok()
    .and_then(|bytes| parse_snapshot_pb(&bytes).created_unix)
    .and_then(rfc3339)
    // `snapshot.pb` is rewritten when a snapshot is loaded, so the file's own
    // mtime is not the creation time; the directory's is closer, and it is only
    // ever a fallback for a header we could not read.
    .or_else(|| {
      std::fs::metadata(dir)
        .and_then(|m| m.modified())
        .ok()
        .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339())
    });
  snapshot
}

/// The prefix an import unpacks under. Older versions unpacked imports into
/// `snapshots/.incoming-<name>`; an import now unpacks into
/// `<devices>/.incoming-<id>` and becomes a new device.
///
/// A dot leads, so it never collides with a snapshot or an AVD name.
pub const STAGING_PREFIX: &str = ".incoming-";

/// Remove staging directories under `dir` that no running import owns.
///
/// A crash or a quit during an import leaves one behind, gigabytes in size,
/// that nothing lists. `in_use` names the ones that are still being written.
/// Returns what it removed.
pub fn sweep_staging(dir: &Path, in_use: &dyn Fn(&str) -> bool) -> Vec<PathBuf> {
  let Ok(entries) = std::fs::read_dir(dir) else {
    return Vec::new();
  };
  let mut removed = Vec::new();
  for entry in entries.flatten() {
    let Some(name) = entry.file_name().to_str().map(str::to_string) else {
      continue;
    };
    if !name.starts_with(STAGING_PREFIX) || in_use(&name) {
      continue;
    }
    let path = entry.path();
    let gone = if path.is_dir() {
      std::fs::remove_dir_all(&path)
    } else {
      std::fs::remove_file(&path)
    };
    match gone {
      Ok(()) => removed.push(path),
      Err(error) => log::warn!(
        "could not remove the import leftover {}: {error}",
        path.display()
      ),
    }
  }
  removed
}

/// List every snapshot in an AVD's `snapshots/` directory.
///
/// An AVD that has never been snapshotted has no `snapshots/` directory at all,
/// which is an empty list rather than an error.
pub fn list_on_disk(avd_dir: &Path) -> Result<Vec<Snapshot>, SnapshotError> {
  let root = snapshots_dir(avd_dir);
  let entries = match std::fs::read_dir(&root) {
    Ok(entries) => entries,
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
    Err(error) => return Err(SnapshotError::io("read", &root, &error)),
  };
  let mut out = Vec::new();
  for entry in entries.flatten() {
    let path = entry.path();
    if !path.is_dir() {
      continue;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
      continue;
    };
    // An import unpacks into `.incoming-<name>` and renames it into place only
    // once it is complete. Listing that half-written directory would offer a
    // user a snapshot that does not exist yet, so hidden entries are skipped —
    // and a crashed import leaves one behind, so this is not hypothetical.
    if name.starts_with('.') {
      continue;
    }
    // A partially written *save* is different: its directory has the real name
    // and is still listed, because a user needs to be able to delete it. That
    // is what `has_ram: Some(false)` is for.
    out.push(read_one(&path, name));
  }
  out.sort_by(|a, b| {
    b.is_quickboot
      .cmp(&a.is_quickboot)
      .then_with(|| a.name.cmp(&b.name))
  });
  Ok(out)
}

/// Delete one snapshot's directory.
pub fn delete_on_disk(avd_dir: &Path, name: &str) -> Result<(), SnapshotError> {
  super::policy::validate_snapshot_name(name).map_err(SnapshotError::invalid)?;
  let dir = snapshots_dir(avd_dir).join(name);
  if !dir.exists() {
    return Ok(());
  }
  std::fs::remove_dir_all(&dir).map_err(|e| SnapshotError::io("delete", &dir, &e))
}

#[cfg(test)]
mod tests {
  use super::{
    ConsoleRow, STAGING_PREFIX, Snapshot, SnapshotSource, apply_disk_table, avd_dir_from_pointer,
    delete_on_disk, list_on_disk, merge, parse_console_list, parse_snapshot_pb, parse_vm_size,
    read_one, resolve_avd_dir, snapshots_dir, sweep_staging,
  };
  use crate::snapshot::qcow2::{DiskSnapshot, DiskTable};
  use std::path::Path;

  // -- pointer files --------------------------------------------------------

  /// Verbatim `~/.android/avd/Pixel_9a.ini` from this machine. Note that the
  /// AVD named `Pixel_9a` lives in `Pixel_9a_2.avd`.
  const REAL_POINTER: &str = "avd.ini.encoding=UTF-8\npath=/Users/user/.android/avd/Pixel_9a_2.avd\npath.rel=avd/Pixel_9a_2.avd\ntarget=android-36\n";

  #[test]
  fn a_pointer_ini_names_a_directory_that_is_not_the_avd_name() {
    // The trap this function exists for: Pixel_9a lives in Pixel_9a_2.avd.
    assert_eq!(
      avd_dir_from_pointer(REAL_POINTER),
      Some(Path::new("/Users/user/.android/avd/Pixel_9a_2.avd").to_path_buf())
    );
  }

  #[test]
  fn a_pointer_without_a_usable_path_is_ignored() {
    assert_eq!(avd_dir_from_pointer("target=android-36\n"), None);
    assert_eq!(avd_dir_from_pointer("path=\n"), None);
  }

  #[test]
  fn resolve_prefers_the_pointer_and_falls_back_to_the_conventional_name() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path();
    // The real directory, deliberately not named after the AVD.
    let real = root.join("Pixel_9a_2.avd");
    std::fs::create_dir_all(&real).expect("mkdir");
    std::fs::write(
      root.join("Pixel_9a.ini"),
      format!("path={}\n", real.display()),
    )
    .expect("write");
    assert_eq!(resolve_avd_dir(root, "Pixel_9a"), real);
    // No pointer: EmuFleet's own layout.
    assert_eq!(
      resolve_avd_dir(root, "Fresh"),
      root.join("Fresh.avd"),
      "a device this app created has no pointer to follow"
    );
  }

  #[test]
  fn a_pointer_naming_a_missing_directory_falls_back_rather_than_returning_a_dead_path() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path();
    std::fs::write(root.join("Gone.ini"), "path=/nowhere/at/all.avd\n").expect("write");
    assert_eq!(resolve_avd_dir(root, "Gone"), root.join("Gone.avd"));
  }

  // -- snapshot.pb ----------------------------------------------------------

  /// The first sixteen bytes of a real
  /// `Pixel_9a_2.avd/snapshots/default_boot/snapshot.pb`.
  const REAL_PB_HEAD: &[u8] = &[
    0x08, 0xf2, 0x90, 0x05, 0x10, 0xb3, 0xc3, 0xff, 0xce, 0x06, 0x1a, 0x06, 0x08, 0x01, 0x12, 0x00,
  ];

  #[test]
  fn a_real_snapshot_pb_header_decodes_to_its_known_creation_time() {
    // 1776279987 is 2026-04-15 23:06:27, matching the directory's mtime and
    // sitting ten seconds after the time the console's own list reported.
    let parsed = parse_snapshot_pb(REAL_PB_HEAD);
    assert_eq!(parsed.version, Some(84082));
    assert_eq!(parsed.created_unix, Some(1_776_279_987));
  }

  #[test]
  fn the_other_two_real_snapshots_decode_to_their_known_times() {
    // Pixel_9a: 2026-03-11 18:27:33.
    let pixel = parse_snapshot_pb(&[0x08, 0xf2, 0x90, 0x05, 0x10, 0xd5, 0xf7, 0xc5, 0xcd, 0x06]);
    assert_eq!(pixel.created_unix, Some(1_773_239_253));
    // Medium_Phone: 2025-10-23.
    let medium = parse_snapshot_pb(&[0x08, 0xf2, 0x90, 0x05, 0x10, 0xaa, 0xc1, 0xe7, 0xc7, 0x06]);
    assert_eq!(medium.created_unix, Some(1_761_206_442));
    // The version field is the same constant on all three, which is what makes
    // it readable as a format version rather than as data.
    assert_eq!(pixel.version, medium.version);
  }

  #[test]
  fn an_implausible_timestamp_is_refused_rather_than_shown() {
    // Field 2 = 1, i.e. 1970. The numbering is inferred, so a value that
    // cannot be a snapshot date means we misread the field.
    let parsed = parse_snapshot_pb(&[0x08, 0xf2, 0x90, 0x05, 0x10, 0x01]);
    assert_eq!(parsed.created_unix, None);
    assert_eq!(parsed.version, Some(84082));
  }

  #[test]
  fn a_truncated_or_empty_snapshot_pb_never_panics() {
    for len in 0..REAL_PB_HEAD.len() {
      let _ = parse_snapshot_pb(&REAL_PB_HEAD[..len]);
    }
    assert_eq!(parse_snapshot_pb(&[]), super::SnapshotPb::default());
  }

  #[test]
  fn a_garbage_snapshot_pb_never_panics_or_loops() {
    // An unterminated varint, an over-long one, and a bogus wire type.
    for bytes in [
      vec![0xff; 32],
      vec![
        0x08, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
      ],
      vec![0x0f, 0x01, 0x02],
      // A length-delimited field claiming more bytes than exist.
      vec![0x1a, 0xff, 0x7f, 0x01],
    ] {
      let _ = parse_snapshot_pb(&bytes);
    }
  }

  // -- the console table ----------------------------------------------------

  /// Verbatim from `adb -s emulator-5554 emu avd snapshot list` on this
  /// machine, including the console's own `OK` terminator.
  const REAL_LIST: &str = "List of snapshots present on all disks:\nID        TAG                 VM SIZE                DATE       VM CLOCK\n--        default_boot            68M 2026-04-15 23:06:17   10:02:24.002\nOK\n";

  #[test]
  fn the_real_console_table_parses_field_for_field() {
    let rows = parse_console_list(REAL_LIST);
    assert_eq!(
      rows,
      vec![ConsoleRow {
        // The TAG column, not the ID column: ID is QEMU's slot and is "--".
        name: "default_boot".to_string(),
        vm_size_bytes: Some(68 * 1024 * 1024),
        date: Some("2026-04-15 23:06:17".to_string()),
        vm_clock: Some("10:02:24.002".to_string()),
      }]
    );
  }

  #[test]
  fn an_empty_list_yields_no_rows() {
    assert!(parse_console_list("List of snapshots present on all disks:\nOK\n").is_empty());
    assert!(parse_console_list("").is_empty());
  }

  #[test]
  fn several_snapshots_parse_and_a_name_with_a_space_survives() {
    // Column widths shift with the size value, so this anchors on the date.
    let text = "ID        TAG                 VM SIZE                DATE       VM CLOCK\n\
                --        default_boot            68M 2026-04-15 23:06:17   10:02:24.002\n\
                --        signed in twice        1.5G 2026-04-16 09:00:00   00:11:22.333\n\
                OK\n";
    let rows = parse_console_list(text);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].name, "signed in twice");
    assert_eq!(rows[1].vm_size_bytes, Some(1024 * 1024 * 1024 * 3 / 2));
  }

  #[test]
  fn a_row_without_a_date_column_is_still_listed() {
    // Never hide a snapshot the user's own emulator can see.
    let text = "ID        TAG        VM SIZE   DATE   VM CLOCK\n--        halfwritten\nOK\n";
    let rows = parse_console_list(text);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "halfwritten");
    assert_eq!(rows[0].date, None);
  }

  #[test]
  fn a_refusal_terminates_the_table_instead_of_becoming_a_row() {
    let text = "ID  TAG  VM SIZE  DATE  VM CLOCK\nKO: Snapshot save is disabled\n";
    assert!(parse_console_list(text).is_empty());
  }

  #[test]
  fn text_before_the_header_is_not_mistaken_for_data() {
    assert!(parse_console_list("some preamble\nand more\n").is_empty());
  }

  // -- sizes ----------------------------------------------------------------

  #[test]
  fn the_rounded_size_column_uses_1024_based_units() {
    assert_eq!(parse_vm_size("68M"), Some(68 * 1024 * 1024));
    assert_eq!(parse_vm_size("1.5G"), Some(1_610_612_736));
    assert_eq!(parse_vm_size("512K"), Some(512 * 1024));
    assert_eq!(parse_vm_size("42"), Some(42));
    assert_eq!(parse_vm_size("0"), Some(0));
  }

  #[test]
  fn an_unparsable_size_is_none_rather_than_zero() {
    // Zero would render as "0 B", which is a lie; absent renders as unknown.
    assert_eq!(parse_vm_size(""), None);
    assert_eq!(parse_vm_size("--"), None);
    assert_eq!(parse_vm_size("huge"), None);
    assert_eq!(parse_vm_size("-5M"), None);
  }

  // -- merging --------------------------------------------------------------

  fn disk_snapshot(name: &str, size: u64) -> Snapshot {
    let mut s = Snapshot::named(name.to_string(), SnapshotSource::Disk);
    s.size_bytes = Some(size);
    s.has_ram = Some(true);
    s
  }

  #[test]
  fn merging_keeps_the_exact_on_disk_size_over_the_rounded_console_one() {
    let merged = merge(
      vec![disk_snapshot("default_boot", 51_224_878)],
      &[ConsoleRow {
        name: "default_boot".to_string(),
        vm_size_bytes: Some(68 * 1024 * 1024),
        date: Some("2026-04-15 23:06:17".to_string()),
        vm_clock: Some("10:02:24.002".to_string()),
      }],
    );
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].size_bytes, Some(51_224_878));
    assert_eq!(merged[0].vm_size_bytes, Some(68 * 1024 * 1024));
    assert_eq!(merged[0].source, SnapshotSource::Both);
    assert_eq!(merged[0].vm_clock.as_deref(), Some("10:02:24.002"));
  }

  #[test]
  fn a_snapshot_only_the_console_knows_about_is_still_listed() {
    let merged = merge(
      Vec::new(),
      &[ConsoleRow {
        name: "in_memory_only".to_string(),
        vm_size_bytes: Some(1024),
        date: Some("2026-01-01 00:00:00".to_string()),
        vm_clock: None,
      }],
    );
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].source, SnapshotSource::Console);
    assert_eq!(
      merged[0].has_ram, None,
      "the console listing a snapshot is not evidence its ram.bin exists"
    );
  }

  #[test]
  fn a_snapshot_only_the_disk_knows_about_survives_a_merge() {
    let merged = merge(vec![disk_snapshot("cold", 10)], &[]);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].source, SnapshotSource::Disk);
  }

  #[test]
  fn quick_boot_sorts_first_and_the_rest_alphabetically() {
    let merged = merge(
      vec![
        disk_snapshot("zulu", 1),
        disk_snapshot("default_boot", 2),
        disk_snapshot("alpha", 3),
      ],
      &[],
    );
    let names: Vec<&str> = merged.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["default_boot", "alpha", "zulu"]);
    assert!(merged[0].is_quickboot);
    assert!(!merged[1].is_quickboot);
  }

  // -- disk IO --------------------------------------------------------------

  /// Build a snapshot directory with the file set a real one has.
  fn make_snapshot(avd: &Path, name: &str, ram: &[u8]) {
    let dir = snapshots_dir(avd).join(name);
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(dir.join("ram.bin"), ram).expect("ram");
    std::fs::write(dir.join("snapshot.pb"), REAL_PB_HEAD).expect("pb");
    std::fs::write(dir.join("screenshot.png"), b"\x89PNG\r\n\x1a\n").expect("png");
    std::fs::write(dir.join("hardware.ini"), b"hw.ramSize=2048\n").expect("hw");
  }

  #[test]
  fn a_snapshot_directory_is_read_with_its_size_date_and_screenshot() {
    let temp = tempfile::tempdir().expect("tempdir");
    let avd = temp.path().join("Test.avd");
    make_snapshot(&avd, "default_boot", &[7u8; 4096]);

    let read = read_one(&snapshots_dir(&avd).join("default_boot"), "default_boot");
    assert!(read.is_quickboot);
    assert_eq!(read.has_ram, Some(true));
    assert!(read.screenshot_path.is_some());
    // 4096 of ram + the three small files.
    assert!(read.size_bytes.unwrap_or(0) > 4096, "{read:?}");
    assert!(
      read
        .created_at
        .as_deref()
        .unwrap_or("")
        .starts_with("2026-04-15"),
      "date should come from snapshot.pb, got {:?}",
      read.created_at
    );
  }

  #[test]
  fn a_snapshot_without_a_readable_header_falls_back_to_the_directory_time() {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path().join("snap");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(dir.join("ram.bin"), b"x").expect("ram");
    let read = read_one(&dir, "snap");
    assert!(read.created_at.is_some(), "should fall back to mtime");
  }

  #[test]
  fn a_snapshot_missing_its_ram_image_is_listed_but_marked_unrestorable() {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = snapshots_dir(&temp.path().join("A.avd")).join("halfwritten");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let listed = list_on_disk(&temp.path().join("A.avd")).expect("list");
    assert_eq!(
      listed.len(),
      1,
      "a user still needs to be able to delete it"
    );
    assert_eq!(listed[0].has_ram, Some(false));
  }

  #[test]
  fn an_avd_that_was_never_snapshotted_lists_empty_rather_than_failing() {
    let temp = tempfile::tempdir().expect("tempdir");
    let avd = temp.path().join("Fresh.avd");
    std::fs::create_dir_all(&avd).expect("mkdir");
    assert_eq!(list_on_disk(&avd).expect("list"), Vec::new());
  }

  #[test]
  fn listing_finds_every_snapshot_and_ignores_stray_files() {
    let temp = tempfile::tempdir().expect("tempdir");
    let avd = temp.path().join("A.avd");
    make_snapshot(&avd, "default_boot", &[0u8; 16]);
    make_snapshot(&avd, "signed-in", &[0u8; 16]);
    std::fs::write(snapshots_dir(&avd).join("stray.txt"), b"x").expect("write");
    let listed = list_on_disk(&avd).expect("list");
    let names: Vec<&str> = listed.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["default_boot", "signed-in"]);
  }

  #[test]
  fn a_crashed_imports_staging_directory_is_never_offered_as_a_snapshot() {
    // An import unpacks into `.incoming-<name>` and renames it into place at
    // the end. If the app dies in between, the leftover must not appear in the
    // list as a snapshot a user can try to boot from.
    let temp = tempfile::tempdir().expect("tempdir");
    let avd = temp.path().join("A.avd");
    make_snapshot(&avd, "default_boot", &[0u8; 16]);
    make_snapshot(&avd, &format!("{}half", super::STAGING_PREFIX), &[0u8; 16]);
    let listed = list_on_disk(&avd).expect("list");
    let names: Vec<&str> = listed.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["default_boot"]);
  }

  #[test]
  fn a_leftover_staging_directory_is_swept_unless_an_import_owns_it() {
    let temp = tempfile::tempdir().expect("tempdir");
    for name in [
      format!("{STAGING_PREFIX}old"),
      format!("{STAGING_PREFIX}live"),
      "emufleet_a.avd".to_string(),
    ] {
      std::fs::create_dir_all(temp.path().join(name)).expect("mkdir");
    }
    let removed = sweep_staging(temp.path(), &|name| name.ends_with("live"));
    assert_eq!(removed.len(), 1);
    assert!(!temp.path().join(format!("{STAGING_PREFIX}old")).exists());
    assert!(temp.path().join(format!("{STAGING_PREFIX}live")).exists());
    assert!(temp.path().join("emufleet_a.avd").exists());
  }

  #[test]
  fn a_snapshot_without_its_disk_part_cannot_load() {
    let mut snapshots = vec![
      Snapshot::named("kept".to_string(), SnapshotSource::Disk),
      Snapshot::named("orphan".to_string(), SnapshotSource::Disk),
    ];
    let table = DiskTable::from_parts(vec![(
      std::path::PathBuf::from("/a/userdata-qemu.img.qcow2"),
      vec![DiskSnapshot {
        name: "kept".to_string(),
        vm_state_bytes: 4096,
      }],
    )]);
    apply_disk_table(&mut snapshots, &table);
    assert_eq!(snapshots[0].has_disk_state, Some(true));
    assert_eq!(snapshots[0].disk_state_bytes, Some(4096));
    assert!(snapshots[0].loadable());
    assert_eq!(snapshots[1].has_disk_state, Some(false));
    assert!(!snapshots[1].loadable());

    // No overlays proves nothing.
    let mut unknown = vec![Snapshot::named("x".to_string(), SnapshotSource::Disk)];
    apply_disk_table(&mut unknown, &DiskTable::default());
    assert_eq!(unknown[0].has_disk_state, None);
  }

  #[test]
  fn deleting_removes_the_directory_and_is_idempotent() {
    let temp = tempfile::tempdir().expect("tempdir");
    let avd = temp.path().join("A.avd");
    make_snapshot(&avd, "gone", &[0u8; 16]);
    delete_on_disk(&avd, "gone").expect("delete");
    assert!(!snapshots_dir(&avd).join("gone").exists());
    // Deleting again is not an error: the desired state is already true.
    delete_on_disk(&avd, "gone").expect("second delete");
  }

  #[test]
  fn deleting_refuses_a_name_that_would_escape_the_snapshots_directory() {
    let temp = tempfile::tempdir().expect("tempdir");
    let avd = temp.path().join("A.avd");
    std::fs::create_dir_all(&avd).expect("mkdir");
    let sentinel = avd.join("config.ini");
    std::fs::write(&sentinel, b"keep me").expect("write");
    let error = delete_on_disk(&avd, "../config.ini").expect_err("must refuse");
    assert_eq!(error.kind, crate::snapshot::SnapshotErrorKind::Invalid);
    assert!(sentinel.exists(), "the AVD's own files must be untouched");
  }

  // -- the wire contract ----------------------------------------------------

  /// `src/types/snapshot.ts` mirrors these names by hand. A rename on this side
  /// would otherwise reach the UI as an undefined field at runtime, on a user's
  /// machine, rather than as a failing test here.
  #[test]
  fn the_snapshot_wire_shape_is_the_one_the_frontend_types_mirror() {
    let mut snapshot = Snapshot::named("default_boot".to_string(), SnapshotSource::Both);
    snapshot.size_bytes = Some(51_224_878);
    snapshot.created_at = Some("2026-04-15T23:06:27+00:00".to_string());
    snapshot.vm_size_bytes = Some(71_303_168);
    snapshot.vm_clock = Some("10:02:24.002".to_string());
    snapshot.screenshot_path = Some("/tmp/screenshot.png".to_string());
    snapshot.has_ram = Some(true);

    let json: serde_json::Value = serde_json::to_value(&snapshot).expect("serialize");
    let object = json.as_object().expect("an object");
    let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
      keys,
      [
        "createdAt",
        "diskStateBytes",
        "hasDiskState",
        "hasRam",
        "isQuickboot",
        "name",
        "screenshotPath",
        "sizeBytes",
        "source",
        "vmClock",
        "vmSizeBytes",
      ]
    );
    assert_eq!(object["source"], serde_json::json!("both"));
    assert_eq!(object["isQuickboot"], serde_json::json!(true));
  }

  #[test]
  fn an_absent_field_is_null_on_the_wire_rather_than_missing() {
    // The TypeScript types declare `number | null`, not `number | undefined`.
    let json = serde_json::to_value(Snapshot::named("x".to_string(), SnapshotSource::Console))
      .expect("serialize");
    assert_eq!(json["sizeBytes"], serde_json::Value::Null);
    assert_eq!(json["createdAt"], serde_json::Value::Null);
    assert_eq!(json["screenshotPath"], serde_json::Value::Null);
  }
}
