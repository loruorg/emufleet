//! The download cache: partial archives and what they belong to.
//!
//! An archive downloads to `<cache>/<checksum>.zip.part`. A small record beside
//! it, `<checksum>.zip.part.json`, names the package and says whether the user
//! paused it. At launch the app reads these records to continue the downloads
//! a quit or a crash stopped. A finished install deletes its archive, so the
//! cache holds only work that is not done.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const RECORD_SUFFIX: &str = ".json";

/// What the record beside a partial archive says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
  package: String,
  /// The archive size the manifest gave.
  size: u64,
  paused: bool,
}

/// A download that stopped before it finished.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Interrupted {
  pub package: String,
  /// Bytes already on disk.
  pub bytes: u64,
  pub total: u64,
  /// True when the user paused it. A paused download waits for Resume.
  pub paused: bool,
}

fn record_path(partial: &Path) -> PathBuf {
  let mut name = partial.as_os_str().to_owned();
  name.push(RECORD_SUFFIX);
  PathBuf::from(name)
}

fn read_record(path: &Path) -> Option<Record> {
  serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

fn write_record(partial: &Path, record: &Record) {
  match serde_json::to_string(record) {
    Ok(json) => {
      if let Err(error) = fs::write(record_path(partial), json) {
        log::warn!("download record for {}: {error}", record.package);
      }
    }
    Err(error) => log::warn!("download record for {}: {error}", record.package),
  }
}

/// Note that `partial` is the download of `package`.
pub fn remember(partial: &Path, package: &str, size: u64) {
  write_record(
    partial,
    &Record {
      package: package.to_string(),
      size,
      paused: false,
    },
  );
}

/// Mark the download of `package` as paused by the user.
pub fn mark_paused(cache_root: &Path, package: &str) {
  for (partial, mut record) in records(cache_root) {
    if record.package == package {
      record.paused = true;
      write_record(&partial, &record);
    }
  }
}

/// Drop the kept download of `package`, for a paused download the user
/// cancels.
pub fn forget_package(cache_root: &Path, package: &str) {
  for (partial, record) in records(cache_root) {
    if record.package == package {
      forget(&partial);
    }
  }
}

/// Remove a partial archive and its record.
pub fn forget(partial: &Path) {
  for path in [partial.to_path_buf(), record_path(partial)] {
    if let Err(error) = fs::remove_file(&path)
      && error.kind() != std::io::ErrorKind::NotFound
    {
      log::warn!("could not remove {}: {error}", path.display());
    }
  }
}

/// Every record with its partial archive. A record whose archive is gone is
/// removed.
fn records(cache_root: &Path) -> Vec<(PathBuf, Record)> {
  let Ok(entries) = fs::read_dir(cache_root) else {
    return Vec::new();
  };
  let mut out = Vec::new();
  for entry in entries.flatten() {
    let path = entry.path();
    let name = path.to_string_lossy();
    let Some(partial) = name.strip_suffix(RECORD_SUFFIX) else {
      continue;
    };
    let partial = PathBuf::from(partial);
    match read_record(&path) {
      Some(record) if partial.is_file() => out.push((partial, record)),
      _ => {
        let _ = fs::remove_file(&path);
      }
    }
  }
  out
}

/// Downloads that stopped before they finished, except `running` ones.
pub fn interrupted(cache_root: &Path, running: &[String]) -> Vec<Interrupted> {
  let mut out: Vec<Interrupted> = records(cache_root)
    .into_iter()
    .filter(|(_, record)| !running.contains(&record.package))
    .map(|(partial, record)| Interrupted {
      bytes: fs::metadata(&partial).map(|m| m.len()).unwrap_or(0),
      total: record.size,
      package: record.package,
      paused: record.paused,
    })
    .collect();
  out.sort_by(|a, b| a.package.cmp(&b.package));
  out
}

/// Bytes the cache holds, without the downloads of `running` packages.
pub fn size(cache_root: &Path, running: &[String]) -> u64 {
  let keep = kept(cache_root, running);
  let Ok(entries) = fs::read_dir(cache_root) else {
    return 0;
  };
  entries
    .flatten()
    .filter(|entry| !keep.contains(&entry.path()))
    .filter_map(|entry| entry.metadata().ok())
    .filter(|meta| meta.is_file())
    .map(|meta| meta.len())
    .sum()
}

/// The files of running downloads, which a clear must not touch.
fn kept(cache_root: &Path, running: &[String]) -> Vec<PathBuf> {
  records(cache_root)
    .into_iter()
    .filter(|(_, record)| running.contains(&record.package))
    .flat_map(|(partial, _)| [record_path(&partial), partial])
    .collect()
}

/// Remove every file in the cache except the downloads of `running` packages.
/// Returns the bytes removed.
pub fn clear(cache_root: &Path, running: &[String]) -> Result<u64, String> {
  let keep = kept(cache_root, running);
  let entries = match fs::read_dir(cache_root) {
    Ok(entries) => entries,
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
    Err(error) => return Err(format!("read {}: {error}", cache_root.display())),
  };
  let mut removed = 0u64;
  for entry in entries.flatten() {
    let path = entry.path();
    if keep.contains(&path) {
      continue;
    }
    let Ok(meta) = entry.metadata() else {
      continue;
    };
    if !meta.is_file() {
      continue;
    }
    fs::remove_file(&path).map_err(|e| format!("remove {}: {e}", path.display()))?;
    removed += meta.len();
  }
  Ok(removed)
}

#[cfg(test)]
mod tests {
  use super::*;
  use tempfile::TempDir;

  fn partial(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(format!("{name}.zip.part"));
    fs::write(&path, bytes).expect("write");
    path
  }

  #[test]
  fn an_interrupted_download_is_found_with_its_bytes() {
    let dir = TempDir::new().expect("tempdir");
    let a = partial(dir.path(), "sha1-a", b"abc");
    remember(&a, "emulator", 10);
    let found = interrupted(dir.path(), &[]);
    assert_eq!(
      found,
      vec![Interrupted {
        package: "emulator".to_string(),
        bytes: 3,
        total: 10,
        paused: false,
      }]
    );
    assert!(interrupted(dir.path(), &["emulator".to_string()]).is_empty());
  }

  #[test]
  fn a_paused_download_stays_paused() {
    let dir = TempDir::new().expect("tempdir");
    let a = partial(dir.path(), "sha1-a", b"abc");
    remember(&a, "platform-tools", 10);
    mark_paused(dir.path(), "platform-tools");
    assert!(interrupted(dir.path(), &[])[0].paused);
  }

  #[test]
  fn a_paused_download_can_be_dropped_by_package() {
    let dir = TempDir::new().expect("tempdir");
    let a = partial(dir.path(), "sha1-a", b"abc");
    remember(&a, "emulator", 10);
    let b = partial(dir.path(), "sha1-b", b"abc");
    remember(&b, "platform-tools", 10);
    forget_package(dir.path(), "emulator");
    assert!(!a.exists());
    assert!(b.exists());
  }

  #[test]
  fn a_record_without_its_archive_is_dropped() {
    let dir = TempDir::new().expect("tempdir");
    let a = dir.path().join("sha1-a.zip.part");
    remember(&a, "emulator", 10);
    assert!(interrupted(dir.path(), &[]).is_empty());
    assert!(!record_path(&a).exists());
  }

  #[test]
  fn forget_removes_the_archive_and_the_record() {
    let dir = TempDir::new().expect("tempdir");
    let a = partial(dir.path(), "sha1-a", b"abc");
    remember(&a, "emulator", 10);
    forget(&a);
    assert!(!a.exists());
    assert!(!record_path(&a).exists());
    forget(&a);
  }

  #[test]
  fn clear_keeps_running_downloads_and_counts_the_rest() {
    let dir = TempDir::new().expect("tempdir");
    let running = partial(dir.path(), "sha1-a", b"12345");
    remember(&running, "emulator", 10);
    let stale = partial(dir.path(), "sha1-b", b"123");
    remember(&stale, "platform-tools", 10);
    fs::write(dir.path().join("sha1-c.zip"), b"1234567").expect("write");

    let keep = ["emulator".to_string()];
    let before = size(dir.path(), &keep);
    let removed = clear(dir.path(), &keep).expect("clear");
    assert_eq!(removed, before);
    assert!(running.exists());
    assert!(!stale.exists());
    assert!(!dir.path().join("sha1-c.zip").exists());
    assert_eq!(size(dir.path(), &keep), 0);
  }

  #[test]
  fn clear_of_a_missing_cache_is_nothing() {
    let dir = TempDir::new().expect("tempdir");
    assert_eq!(clear(&dir.path().join("missing"), &[]).expect("ok"), 0);
  }
}
