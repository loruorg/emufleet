//! Crash-safe JSON persistence.
//!
//! `devices.json` is the only record that the multi-gigabyte `.avd` trees on
//! disk belong to anybody. It used to be written with a bare `fs::write`
//! (truncate, then write, with the result thrown away) and read with
//! `unwrap_or_default()`, so a crash mid-write — or any parse failure — silently
//! erased every device the user had, while the disk images stayed behind
//! forever, unreferenced and invisible.
//!
//! The write here is the standard durable-rename dance: write a sibling temp
//! file, `fsync` it, keep one `.bak` of the previous good copy, rename over the
//! target, then `fsync` the directory so the rename itself survives a power
//! cut. The read never defaults on a parse failure: it recovers from the `.bak`
//! if it can, and otherwise moves the unreadable file aside under a timestamped
//! name and says so.

use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Suffix of the single retained backup.
const BACKUP_SUFFIX: &str = "bak";
/// Marker in the name of a file that failed to parse.
const CORRUPT_MARKER: &str = "corrupt";

/// The `.bak` sibling of a data file.
pub fn backup_path(path: &Path) -> PathBuf {
  let mut name = path.file_name().unwrap_or_default().to_os_string();
  name.push(".");
  name.push(BACKUP_SUFFIX);
  path.with_file_name(name)
}

/// Where a file that failed to parse gets moved. `stamp` is caller-supplied so
/// the name is deterministic in tests; production passes a UTC timestamp.
///
/// A numeric suffix is appended when the name is already taken, so a user who
/// hits this twice in the same second still keeps both copies.
pub fn quarantine_path(path: &Path, stamp: &str) -> PathBuf {
  let base = {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{CORRUPT_MARKER}-{stamp}"));
    path.with_file_name(name)
  };
  if !base.exists() {
    return base;
  }
  for n in 2..1000u32 {
    let mut name = base.file_name().unwrap_or_default().to_os_string();
    name.push(format!("-{n}"));
    let candidate = base.with_file_name(name);
    if !candidate.exists() {
      return candidate;
    }
  }
  base
}

/// UTC stamp used in quarantine names, e.g. `20260829T014500Z`.
pub fn now_stamp() -> String {
  chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string()
}

/// Write `bytes` to `path` so that a crash at any instant leaves either the
/// previous contents or the new ones, never a truncated file.
pub fn write_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
  let parent = path.parent().unwrap_or(Path::new("."));
  fs::create_dir_all(parent)?;

  let temp = temp_path(path);
  {
    let mut file = File::create(&temp)?;
    file.write_all(bytes)?;
    // Get the bytes onto the platter before anything points at them.
    file.sync_all()?;
  }

  // Keep one generation back. A failure here is not fatal: the new write is
  // still complete and durable, we just lose the safety net for one round.
  if path.exists() {
    let _ = fs::copy(path, backup_path(path));
  }

  if let Err(e) = fs::rename(&temp, path) {
    let _ = fs::remove_file(&temp);
    return Err(e);
  }

  sync_dir(parent);
  Ok(())
}

/// Serialize and [`write_bytes`]. The error is a message, not a swallowed
/// `let _ =`: the caller is expected to show it.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
  let json = serde_json::to_vec_pretty(value).map_err(|e| format!("serialize {path:?}: {e}"))?;
  write_bytes(path, &json).map_err(|e| format!("write {path:?}: {e}"))
}

/// What a load found.
#[derive(Debug)]
pub enum Load<T> {
  /// The file parsed.
  Loaded(T),
  /// There is no file yet. A first run, not a fault.
  Missing,
  /// The file did not parse, but the `.bak` did. The unreadable file has been
  /// moved to `quarantined` so the next write cannot destroy the evidence.
  Recovered { value: T, quarantined: PathBuf },
  /// Nothing readable survived. The unreadable file is at `quarantined`.
  Quarantined {
    quarantined: PathBuf,
    reason: String,
  },
}

impl<T> Load<T> {
  /// The value if there is one, plus a human-readable warning when the load
  /// was not clean. Never invents an empty value for a file that exists and
  /// failed to parse — that decision belongs to the caller.
  pub fn into_parts(self) -> (Option<T>, Option<String>) {
    match self {
      Self::Loaded(value) => (Some(value), None),
      Self::Missing => (None, None),
      Self::Recovered {
        value,
        quarantined: moved,
      } => (
        Some(value),
        Some(format!(
          "recovered from the backup copy; the unreadable file was kept at {}",
          moved.display()
        )),
      ),
      Self::Quarantined {
        quarantined: moved,
        reason,
      } => (
        None,
        Some(format!(
          "could not be read ({reason}); it was kept at {} and a new one will be started",
          moved.display()
        )),
      ),
    }
  }
}

/// Read and parse `path`, falling back to its `.bak` and quarantining anything
/// unreadable. `stamp` names the quarantine file; see [`now_stamp`].
pub fn load_json<T: DeserializeOwned>(path: &Path, stamp: &str) -> Load<T> {
  let text = match fs::read_to_string(path) {
    Ok(text) => text,
    Err(e) if e.kind() == io::ErrorKind::NotFound => return Load::Missing,
    Err(e) => {
      return Load::Quarantined {
        quarantined: path.to_path_buf(),
        reason: e.to_string(),
      };
    }
  };

  let reason = match serde_json::from_str::<T>(&text) {
    Ok(value) => return Load::Loaded(value),
    Err(e) => e.to_string(),
  };

  // The main file is unreadable. Try the backup before giving up on it, but
  // move the bad file aside either way: the very next save would otherwise
  // overwrite the good `.bak` with the corrupt content.
  let recovered = fs::read_to_string(backup_path(path))
    .ok()
    .and_then(|text| serde_json::from_str::<T>(&text).ok());

  let quarantined = quarantine_path(path, stamp);
  if fs::rename(path, &quarantined).is_err() {
    // A rename across the same directory should not fail, but if it does the
    // file is still there and still unreadable; report it where it lies.
    return match recovered {
      Some(value) => Load::Recovered {
        value,
        quarantined: path.to_path_buf(),
      },
      None => Load::Quarantined {
        quarantined: path.to_path_buf(),
        reason,
      },
    };
  }

  match recovered {
    Some(value) => Load::Recovered { value, quarantined },
    None => Load::Quarantined {
      quarantined,
      reason,
    },
  }
}

/// A temp name in the same directory, so the later rename stays within one
/// filesystem and is therefore atomic. The pid and a nanosecond counter keep
/// two processes from colliding.
fn temp_path(path: &Path) -> PathBuf {
  let nanos = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map(|d| d.subsec_nanos())
    .unwrap_or(0);
  let stem = path.file_name().unwrap_or_default().to_string_lossy();
  path.with_file_name(format!(".{stem}.tmp-{}-{nanos}", std::process::id()))
}

/// Flush the directory entry so the rename itself is durable.
///
/// Unix only: on Windows a directory cannot be opened as a file through `std`
/// (it needs `FILE_FLAG_BACKUP_SEMANTICS`, which `std` does not expose), and
/// NTFS metadata journaling makes the rename durable on its own.
fn sync_dir(dir: &Path) {
  #[cfg(unix)]
  if let Ok(handle) = File::open(dir) {
    let _ = handle.sync_all();
  }
  #[cfg(not(unix))]
  let _ = dir;
}

#[cfg(test)]
mod tests {
  use super::{Load, backup_path, load_json, quarantine_path, write_bytes, write_json};
  use serde::{Deserialize, Serialize};
  use std::fs;
  use tempfile::TempDir;

  #[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
  struct Record {
    name: String,
    count: u16,
  }

  fn record(name: &str, count: u16) -> Record {
    Record {
      name: name.to_string(),
      count,
    }
  }

  #[test]
  fn a_write_lands_whole_and_leaves_no_temp_file() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("data.json");
    write_json(&path, &record("first", 1)).expect("write");

    let loaded: Record =
      serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("parse");
    assert_eq!(loaded, record("first", 1));

    let leftovers: Vec<_> = fs::read_dir(dir.path())
      .expect("read dir")
      .flatten()
      .map(|e| e.file_name().to_string_lossy().into_owned())
      .filter(|name| name.contains(".tmp-"))
      .collect();
    assert!(
      leftovers.is_empty(),
      "temp files left behind: {leftovers:?}"
    );
  }

  #[test]
  fn the_previous_copy_is_kept_as_a_backup() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("data.json");
    write_json(&path, &record("first", 1)).expect("write");
    assert!(!backup_path(&path).exists(), "nothing to back up yet");

    write_json(&path, &record("second", 2)).expect("write");
    let backup: Record =
      serde_json::from_str(&fs::read_to_string(backup_path(&path)).expect("read bak"))
        .expect("parse bak");
    assert_eq!(backup, record("first", 1));

    let current: Record =
      serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("parse");
    assert_eq!(current, record("second", 2));
  }

  #[test]
  fn write_creates_a_missing_directory() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("nested/deeper/data.json");
    write_bytes(&path, b"{}").expect("write");
    assert_eq!(fs::read_to_string(&path).expect("read"), "{}");
  }

  #[test]
  fn a_missing_file_is_not_a_fault() {
    let dir = TempDir::new().expect("tempdir");
    let load: Load<Record> = load_json(&dir.path().join("absent.json"), "stamp");
    assert!(matches!(load, Load::Missing));
    let (value, warning) = load.into_parts();
    assert!(value.is_none());
    assert!(warning.is_none());
  }

  #[test]
  fn a_good_file_loads() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("data.json");
    write_json(&path, &record("kept", 7)).expect("write");
    let load: Load<Record> = load_json(&path, "stamp");
    assert!(matches!(&load, Load::Loaded(r) if r == &record("kept", 7)));
  }

  #[test]
  fn a_corrupt_file_is_quarantined_rather_than_defaulted() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("devices.json");
    fs::write(&path, b"{ this is not json").expect("write");

    let load: Load<Record> = load_json(&path, "20260829T000000Z");
    let Load::Quarantined {
      quarantined,
      reason,
    } = load
    else {
      panic!("expected a quarantine");
    };

    assert!(
      !path.exists(),
      "the corrupt file must be moved out of the way"
    );
    assert_eq!(
      fs::read_to_string(&quarantined).expect("read quarantine"),
      "{ this is not json"
    );
    assert!(
      quarantined
        .file_name()
        .expect("name")
        .to_string_lossy()
        .contains("corrupt-20260829T000000Z")
    );
    assert!(!reason.is_empty(), "the parse error is reported");
  }

  #[test]
  fn a_corrupt_file_recovers_from_its_backup() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("devices.json");
    write_json(&path, &record("good", 3)).expect("write");
    write_json(&path, &record("also-good", 4)).expect("write");
    // Now the live file is destroyed but the .bak still holds the older copy.
    fs::write(&path, b"\0\0\0truncated").expect("corrupt");

    let load: Load<Record> = load_json(&path, "20260829T000000Z");
    let Load::Recovered { value, quarantined } = load else {
      panic!("expected recovery from the backup");
    };
    assert_eq!(value, record("good", 3));
    assert!(!path.exists(), "the corrupt file is moved aside");
    assert!(quarantined.exists());
  }

  #[test]
  fn two_quarantines_in_the_same_second_do_not_overwrite_each_other() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("devices.json");

    fs::write(&path, b"first bad").expect("write");
    let first = match load_json::<Record>(&path, "same-stamp") {
      Load::Quarantined { quarantined, .. } => quarantined,
      other => panic!("expected quarantine, got {other:?}"),
    };

    fs::write(&path, b"second bad").expect("write");
    let second = match load_json::<Record>(&path, "same-stamp") {
      Load::Quarantined { quarantined, .. } => quarantined,
      other => panic!("expected quarantine, got {other:?}"),
    };

    assert_ne!(first, second);
    assert_eq!(fs::read_to_string(&first).expect("read"), "first bad");
    assert_eq!(fs::read_to_string(&second).expect("read"), "second bad");
  }

  #[test]
  fn quarantine_names_are_siblings_of_the_original() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("devices.json");
    let quarantined = quarantine_path(&path, "STAMP");
    assert_eq!(quarantined.parent(), path.parent());
    assert_eq!(
      quarantined.file_name().expect("name"),
      "devices.json.corrupt-STAMP"
    );
  }

  #[test]
  fn a_quarantine_warning_names_the_file_it_kept() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("devices.json");
    fs::write(&path, b"nope").expect("write");
    let (value, warning) = load_json::<Record>(&path, "STAMP").into_parts();
    assert!(value.is_none());
    let warning = warning.expect("a warning");
    assert!(warning.contains("devices.json.corrupt-STAMP"), "{warning}");
  }
}
