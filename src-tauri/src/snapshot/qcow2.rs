//! The disk half of a snapshot.
//!
//! A snapshot has two parts. The directory `snapshots/<name>/` holds the RAM
//! image, the hardware config and the screenshot. The disk state and the
//! device state are internal qcow2 snapshots with the same name, one in each
//! writable disk overlay of the AVD (`userdata-qemu.img.qcow2`,
//! `encryptionkey.img.qcow2`, `cache.img.qcow2`). The console lists them as
//! "snapshots present on all disks", and `qemu-img info` shows each one with
//! its `vm-state-size`.
//!
//! So a snapshot directory alone cannot load. Deleting only the directory
//! leaves the disk part in the overlays, and a disk resize refuses an overlay
//! that holds internal snapshots. This module reads and removes the disk part.

use super::{SnapshotError, SnapshotErrorKind};
use crate::runtime::proc::{self, hidden_command};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The longest one `qemu-img` call may take. `info` and `snapshot` touch only
/// the image header and the snapshot table, so they answer in milliseconds; a
/// stall means an image on a volume that stopped answering.
const QEMU_IMG_TIMEOUT: Duration = Duration::from_secs(120);

/// The extension of every writable overlay the emulator attaches.
const OVERLAY_EXTENSION: &str = "qcow2";

/// One internal snapshot in one image.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DiskSnapshot {
  pub name: String,
  /// The device state stored with the disk state. The console calls this
  /// "VM SIZE".
  #[serde(rename = "vm-state-size", default)]
  pub vm_state_bytes: u64,
}

#[derive(Deserialize)]
struct Info {
  #[serde(default)]
  snapshots: Vec<DiskSnapshot>,
}

/// The internal snapshots in `qemu-img info --output=json`. Pure.
pub fn parse_info_snapshots(json: &str) -> Result<Vec<DiskSnapshot>, String> {
  serde_json::from_str::<Info>(json)
    .map(|info| info.snapshots)
    .map_err(|error| format!("could not read the qemu-img answer: {error}"))
}

/// Every writable overlay at the top of an AVD directory, sorted.
pub fn overlays(avd_dir: &Path) -> Vec<PathBuf> {
  let Ok(entries) = std::fs::read_dir(avd_dir) else {
    return Vec::new();
  };
  let mut images: Vec<PathBuf> = entries
    .flatten()
    .map(|entry| entry.path())
    .filter(|path| {
      path.is_file() && path.extension().and_then(OsStr::to_str) == Some(OVERLAY_EXTENSION)
    })
    .collect();
  images.sort();
  images
}

fn run(qemu_img: &Path, args: &[&OsStr]) -> Result<String, SnapshotError> {
  let mut command = hidden_command(qemu_img);
  command.args(args);
  let captured = proc::capture(command, QEMU_IMG_TIMEOUT).map_err(|error| {
    SnapshotError::new(
      SnapshotErrorKind::Io,
      format!("Could not run {}: {error}", qemu_img.display()),
    )
  })?;
  if captured.success() {
    return Ok(captured.stdout_text());
  }
  Err(SnapshotError::new(
    SnapshotErrorKind::Refused,
    format!(
      "qemu-img refused {}: {}",
      args
        .iter()
        .map(|arg| arg.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" "),
      captured.combined_text().trim()
    ),
  ))
}

/// The internal snapshots of every overlay of one AVD.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiskTable {
  images: Vec<(PathBuf, Vec<DiskSnapshot>)>,
}

impl DiskTable {
  /// Read the table. `-U` lets a running emulator keep its write lock.
  pub fn read(qemu_img: &Path, avd_dir: &Path) -> Result<Self, SnapshotError> {
    let mut images = Vec::new();
    for image in overlays(avd_dir) {
      let json = run(
        qemu_img,
        &[
          OsStr::new("info"),
          OsStr::new("-U"),
          OsStr::new("--output=json"),
          image.as_os_str(),
        ],
      )?;
      let snapshots = parse_info_snapshots(&json).map_err(|message| {
        SnapshotError::new(
          SnapshotErrorKind::Io,
          format!("{}: {message}", image.display()),
        )
      })?;
      images.push((image, snapshots));
    }
    Ok(Self { images })
  }

  #[cfg(test)]
  pub fn from_parts(images: Vec<(PathBuf, Vec<DiskSnapshot>)>) -> Self {
    Self { images }
  }

  /// True when the AVD has at least one overlay, so the table can prove a
  /// disk part is missing.
  pub fn has_overlays(&self) -> bool {
    !self.images.is_empty()
  }

  /// True when at least one overlay holds a disk part by this name.
  pub fn holds(&self, name: &str) -> bool {
    self.images_holding(name).next().is_some()
  }

  /// The device state stored for one snapshot, over every overlay.
  pub fn vm_state_bytes(&self, name: &str) -> u64 {
    self
      .images
      .iter()
      .flat_map(|(_, snapshots)| snapshots)
      .filter(|snapshot| snapshot.name == name)
      .map(|snapshot| snapshot.vm_state_bytes)
      .sum()
  }

  /// Every name that has a disk part, with the overlays that hold it.
  pub fn names(&self) -> BTreeMap<String, usize> {
    let mut names = BTreeMap::new();
    for (_, snapshots) in &self.images {
      for snapshot in snapshots {
        *names.entry(snapshot.name.clone()).or_insert(0) += 1;
      }
    }
    names
  }

  fn images_holding<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a PathBuf> + 'a {
    self
      .images
      .iter()
      .filter(move |(_, snapshots)| snapshots.iter().any(|snapshot| snapshot.name == name))
      .map(|(image, _)| image)
  }

  /// Remove the disk part of one snapshot from every overlay that holds it.
  /// The AVD must be stopped.
  pub fn delete(&self, qemu_img: &Path, name: &str) -> Result<usize, SnapshotError> {
    let mut removed = 0;
    for image in self.images_holding(name) {
      run(
        qemu_img,
        &[
          OsStr::new("snapshot"),
          OsStr::new("-d"),
          OsStr::new(name),
          image.as_os_str(),
        ],
      )?;
      removed += 1;
    }
    Ok(removed)
  }

  /// Set every overlay that holds this snapshot back to its disk state. The
  /// AVD must be stopped.
  pub fn revert(&self, qemu_img: &Path, name: &str) -> Result<usize, SnapshotError> {
    let mut reverted = 0;
    for image in self.images_holding(name) {
      run(
        qemu_img,
        &[
          OsStr::new("snapshot"),
          OsStr::new("-a"),
          OsStr::new(name),
          image.as_os_str(),
        ],
      )?;
      reverted += 1;
    }
    Ok(reverted)
  }
}

/// `qemu-img` from the SDK, when there is an SDK with one.
pub fn qemu_img() -> Option<PathBuf> {
  let sdk = crate::sdk::detect_sdk()?;
  crate::avd::tools::qemu_img(&crate::avd::tools::emulator_dir(&sdk)).ok()
}

#[cfg(test)]
mod tests {
  use super::{DiskSnapshot, DiskTable, overlays, parse_info_snapshots};
  use std::path::PathBuf;

  /// The shape of `qemu-img info --output=json` for an overlay that holds a
  /// Quick Boot snapshot.
  const INFO: &str = r#"{
    "snapshots": [
      {"icount": 0, "vm-clock-nsec": 2002000, "name": "default_boot",
       "date-sec": 1776279977, "date-nsec": 0, "vm-clock-sec": 36144,
       "id": "1", "vm-state-size": 71303168},
      {"name": "signed-in", "id": "2", "vm-state-size": 0}
    ],
    "virtual-size": 6442450944,
    "filename": "userdata-qemu.img.qcow2",
    "format": "qcow2",
    "backing-filename": "userdata-qemu.img"
  }"#;

  #[test]
  fn the_snapshot_table_is_read_from_the_json_answer() {
    let snapshots = parse_info_snapshots(INFO).expect("parse");
    assert_eq!(snapshots.len(), 2);
    assert_eq!(snapshots[0].name, "default_boot");
    assert_eq!(snapshots[0].vm_state_bytes, 71_303_168);
  }

  #[test]
  fn an_image_with_no_snapshots_has_an_empty_table() {
    let snapshots =
      parse_info_snapshots(r#"{"virtual-size": 1, "format": "qcow2"}"#).expect("parse");
    assert!(snapshots.is_empty());
    assert!(parse_info_snapshots("not json").is_err());
  }

  fn table() -> DiskTable {
    DiskTable::from_parts(vec![
      (
        PathBuf::from("/a/userdata-qemu.img.qcow2"),
        parse_info_snapshots(INFO).expect("parse"),
      ),
      (
        PathBuf::from("/a/cache.img.qcow2"),
        vec![DiskSnapshot {
          name: "default_boot".to_string(),
          vm_state_bytes: 0,
        }],
      ),
    ])
  }

  #[test]
  fn a_snapshot_is_held_when_any_overlay_has_it() {
    let table = table();
    assert!(table.holds("default_boot"));
    assert!(table.holds("signed-in"));
    assert!(!table.holds("gone"));
    assert_eq!(table.vm_state_bytes("default_boot"), 71_303_168);
    assert_eq!(table.names().get("default_boot"), Some(&2));
  }

  #[test]
  fn only_qcow2_files_at_the_top_of_the_avd_are_overlays() {
    let temp = tempfile::tempdir().expect("tempdir");
    for name in [
      "userdata-qemu.img",
      "userdata-qemu.img.qcow2",
      "cache.img.qcow2",
      "config.ini",
    ] {
      std::fs::write(temp.path().join(name), b"x").expect("write");
    }
    std::fs::create_dir(temp.path().join("nested.qcow2")).expect("mkdir");
    let found: Vec<String> = overlays(temp.path())
      .iter()
      .filter_map(|path| path.file_name()?.to_str().map(str::to_string))
      .collect();
    assert_eq!(found, vec!["cache.img.qcow2", "userdata-qemu.img.qcow2"]);
  }
}
