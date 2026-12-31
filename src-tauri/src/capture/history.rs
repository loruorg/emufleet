//! The captures a user made, kept across restarts.
//!
//! The capture list used to live in the window only, so a restart lost it.
//! Each saved screenshot and each recording with files is written to a small
//! JSON file beside the config. A read drops captures whose files are gone.

use super::record::{Recording, RecordingEngine};
use super::screenshot::Screenshot;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The newest captures kept.
pub const KEEP: usize = 100;
const FILE_NAME: &str = "captures.json";

/// One capture on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CaptureEntry {
  #[serde(rename_all = "camelCase")]
  Screenshot {
    device_id: String,
    device_label: String,
    /// The capture stamp, in [`super::TIMESTAMP_FORMAT`].
    captured_at: String,
    path: String,
    bytes: u64,
    width: Option<u32>,
    height: Option<u32>,
  },
  #[serde(rename_all = "camelCase")]
  Recording {
    device_id: String,
    device_label: String,
    started_at: String,
    engine: RecordingEngine,
    files: Vec<String>,
    bytes: u64,
  },
}

impl CaptureEntry {
  /// The entry for a saved screenshot. `None` when it was not saved.
  pub fn from_screenshot(shot: &Screenshot) -> Option<Self> {
    Some(Self::Screenshot {
      device_id: shot.device_id.clone(),
      device_label: shot.device_label.clone(),
      captured_at: shot.captured_at.clone(),
      path: shot.path.clone()?,
      bytes: shot.bytes,
      width: shot.width,
      height: shot.height,
    })
  }

  /// The entry for a recording. `None` when it wrote no file.
  pub fn from_recording(recording: &Recording) -> Option<Self> {
    if recording.files.is_empty() {
      return None;
    }
    Some(Self::Recording {
      device_id: recording.device_id.clone(),
      device_label: recording.device_label.clone(),
      started_at: recording.started_at.clone(),
      engine: recording.engine,
      files: recording
        .files
        .iter()
        .map(|file| file.path.clone())
        .collect(),
      bytes: recording.bytes(),
    })
  }

  fn files(&self) -> Vec<&str> {
    match self {
      Self::Screenshot { path, .. } => vec![path.as_str()],
      Self::Recording { files, .. } => files.iter().map(String::as_str).collect(),
    }
  }

  /// The same entry with only the files that still exist, or `None`.
  fn present(mut self) -> Option<Self> {
    match &mut self {
      Self::Screenshot { path, .. } => Path::new(path).is_file().then_some(self),
      Self::Recording { files, .. } => {
        files.retain(|file| Path::new(file).is_file());
        (!files.is_empty()).then_some(self)
      }
    }
  }
}

/// Add an entry at the front: newest first, no file twice, at most [`KEEP`].
/// Pure.
pub fn add(mut list: Vec<CaptureEntry>, entry: CaptureEntry) -> Vec<CaptureEntry> {
  let files = entry.files();
  list.retain(|existing| !existing.files().iter().any(|file| files.contains(file)));
  list.insert(0, entry);
  list.truncate(KEEP);
  list
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
  static LOCK: Mutex<()> = Mutex::new(());
  LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn load(path: &Path) -> Vec<CaptureEntry> {
  std::fs::read(path)
    .ok()
    .and_then(|body| serde_json::from_slice(&body).ok())
    .unwrap_or_default()
}

fn save(path: &Path, list: &[CaptureEntry]) -> std::io::Result<()> {
  let body = serde_json::to_vec_pretty(list).map_err(std::io::Error::other)?;
  let temp = path.with_extension("json.tmp");
  std::fs::write(&temp, body)?;
  std::fs::rename(&temp, path)
}

/// Remember a capture in the file at `path`.
pub fn remember_at(path: &Path, entry: CaptureEntry) {
  let _guard = lock();
  let list = add(load(path), entry);
  if let Err(error) = save(path, &list) {
    log::warn!(
      "could not save the capture list to {}: {error}",
      path.display()
    );
  }
}

/// The captures in the file at `path` whose files still exist.
pub fn list_at(path: &Path) -> Vec<CaptureEntry> {
  let _guard = lock();
  load(path)
    .into_iter()
    .filter_map(CaptureEntry::present)
    .collect()
}

fn default_path() -> PathBuf {
  crate::paths::config_dir().join(FILE_NAME)
}

/// Remember a capture that is saved.
pub fn remember(entry: CaptureEntry) {
  remember_at(&default_path(), entry);
}

/// Remember a saved screenshot.
pub fn remember_screenshot(shot: &Screenshot) {
  if let Some(entry) = CaptureEntry::from_screenshot(shot) {
    remember(entry);
  }
}

/// Remember a recording that wrote at least one file.
pub fn remember_recording(recording: &Recording) {
  if let Some(entry) = CaptureEntry::from_recording(recording) {
    remember(entry);
  }
}

/// The captures whose files still exist, newest first.
pub fn list() -> Vec<CaptureEntry> {
  list_at(&default_path())
}

/// True when `path` is a screenshot in the list at `store`. A preview reads
/// only such a file, never an arbitrary path from the webview.
pub fn knows_screenshot_at(store: &Path, path: &str) -> bool {
  list_at(store)
    .iter()
    .any(|entry| matches!(entry, CaptureEntry::Screenshot { path: known, .. } if known == path))
}

/// [`knows_screenshot_at`] for the app's own list.
pub fn knows_screenshot(path: &str) -> bool {
  knows_screenshot_at(&default_path(), path)
}

#[cfg(test)]
mod tests {
  use super::{CaptureEntry, KEEP, add, list_at, remember_at};
  use crate::capture::record::RecordingEngine;

  fn shot(path: &str) -> CaptureEntry {
    CaptureEntry::Screenshot {
      device_id: "a".to_string(),
      device_label: "Pixel".to_string(),
      captured_at: "20261115-120000".to_string(),
      path: path.to_string(),
      bytes: 10,
      width: Some(1080),
      height: Some(2400),
    }
  }

  #[test]
  fn the_newest_capture_comes_first_and_a_file_is_listed_once() {
    let list = add(vec![shot("/a.png"), shot("/b.png")], shot("/b.png"));
    let paths: Vec<_> = list.iter().map(|entry| entry.files()[0]).collect();
    assert_eq!(paths, ["/b.png", "/a.png"]);
  }

  #[test]
  fn the_list_keeps_a_fixed_number() {
    let mut list = Vec::new();
    for index in 0..KEEP + 5 {
      list = add(list, shot(&format!("/{index}.png")));
    }
    assert_eq!(list.len(), KEEP);
  }

  #[test]
  fn the_list_survives_a_restart_and_drops_deleted_files() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = temp.path().join("captures.json");
    let kept = temp.path().join("kept.png");
    std::fs::write(&kept, b"png").expect("write");
    let part = temp.path().join("part01.mp4");
    std::fs::write(&part, b"mp4").expect("write");

    remember_at(
      &store,
      shot(&temp.path().join("gone.png").to_string_lossy()),
    );
    remember_at(&store, shot(&kept.to_string_lossy()));
    remember_at(
      &store,
      CaptureEntry::Recording {
        device_id: "a".to_string(),
        device_label: "Pixel".to_string(),
        started_at: "20261115-120100".to_string(),
        engine: RecordingEngine::Console,
        files: vec![
          part.to_string_lossy().into_owned(),
          temp
            .path()
            .join("part02.mp4")
            .to_string_lossy()
            .into_owned(),
        ],
        bytes: 3,
      },
    );

    let listed = list_at(&store);
    assert_eq!(listed.len(), 2, "{listed:?}");
    match &listed[0] {
      CaptureEntry::Recording { files, .. } => assert_eq!(files.len(), 1),
      other => panic!("expected the recording first, got {other:?}"),
    }
  }

  #[test]
  fn only_a_listed_screenshot_may_be_read() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = temp.path().join("captures.json");
    let kept = temp.path().join("kept.png");
    std::fs::write(&kept, b"png").expect("write");
    remember_at(&store, shot(&kept.to_string_lossy()));
    assert!(super::knows_screenshot_at(&store, &kept.to_string_lossy()));
    assert!(!super::knows_screenshot_at(&store, "/etc/passwd"));
  }

  #[test]
  fn an_entry_reaches_the_frontend_with_its_kind() {
    let json = serde_json::to_value(shot("/a.png")).expect("serialize");
    assert_eq!(json["kind"], "screenshot");
    assert_eq!(json["deviceLabel"], "Pixel");
    assert_eq!(json["capturedAt"], "20261115-120000");
  }
}
