//! Moving a snapshot to another machine: the archive format.
//!
//! # A snapshot cannot travel alone
//!
//! The directory `snapshots/<name>/` holds only the RAM image, the hardware
//! config and the screenshot. The disk state and the device state are
//! internal qcow2 snapshots inside the AVD's disk overlays (see
//! [`super::qcow2`]). An archive of the directory alone imports as a snapshot
//! that cannot load.
//!
//! So an archive carries the whole AVD: its `config.ini`, its disk images with
//! the internal snapshots in them, and the one snapshot directory. An import
//! makes a new device from it. It never writes into an existing device, whose
//! disks belong to that device's own snapshots.
//!
//! # The emulator's own tar format
//!
//! `emulator -help-all` describes `-check-snapshot-loadable` as taking a
//! `<snapshot name|exported snapshot tar file>`. Every hand-made tar tried
//! against a real AVD answered `Not loadable / Reason: Unknown.`, also a tar
//! of an AVD's own `default_boot` offered back to that AVD. The tar wording
//! belongs to the emulator's gRPC snapshot service. So this format is
//! EmuFleet's own, and the emulator checks the result after an import with the
//! `<snapshot name>` form of the flag, which answers reliably.
//!
//! # The archive
//!
//! A ZIP:
//!
//! ```text
//! manifest.json        what the archive holds and what it needs to boot
//! snapshot/ram.bin     the snapshot directory, flat
//! snapshot/snapshot.pb
//! avd/config.ini       the AVD directory, without its snapshots/ folder
//! avd/userdata-qemu.img.qcow2
//! avd/modem_simulator/...
//! ```

use super::{SnapshotError, SnapshotErrorKind};
use crate::avd::ini::IniFile;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// The manifest's own version. Format 1 carried the snapshot directory only.
pub const ARCHIVE_FORMAT: u32 = 2;
/// The manifest's entry name inside the archive.
pub const MANIFEST_ENTRY: &str = "manifest.json";
/// The snapshot directory's files sit under this prefix.
pub const SNAPSHOT_PREFIX: &str = "snapshot/";
/// The AVD directory's files sit under this prefix.
pub const AVD_PREFIX: &str = "avd/";
/// The largest manifest read. A real one is a few kilobytes.
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
/// `config.ini` key of the system image directory, relative to the SDK root.
pub const SYSTEM_IMAGE_KEY: &str = "image.sysdir.1";

/// `config.ini` keys recorded so the UI can say what the device is.
pub const RECORDED_HARDWARE_KEYS: &[&str] = &[
  "hw.ramSize",
  "hw.cpu.ncore",
  "hw.lcd.width",
  "hw.lcd.height",
  "hw.lcd.density",
  "disk.dataPartition.size",
];

/// One file inside the archive. `name` is relative to its prefix, with `/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveFile {
  pub name: String,
  pub size_bytes: u64,
}

/// What an archive holds, and what it needs to boot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveManifest {
  pub format: u32,
  /// RFC 3339, when the export was taken.
  pub exported_at: String,
  pub snapshot_name: String,
  /// The device this came from, for the UI to name.
  pub source_device: String,
  pub source_avd: String,
  /// The source AVD directory, so paths that name it can be moved.
  #[serde(default)]
  pub source_avd_dir: String,
  /// The source SDK root, for the same reason.
  #[serde(default)]
  pub source_sdk_root: String,
  #[serde(default)]
  pub preset_id: String,
  pub api_level: u16,
  pub abi: String,
  pub tag: String,
  /// `image.sysdir.1`: the system image the device boots, relative to the
  /// SDK root. It must be installed on the importing machine.
  #[serde(default)]
  pub system_image: String,
  pub hardware: BTreeMap<String, String>,
  /// `emulator -version`, when it was known at export time.
  pub emulator_version: Option<String>,
  /// The snapshot directory.
  pub files: Vec<ArchiveFile>,
  /// The AVD directory, without `snapshots/`.
  #[serde(default)]
  pub avd_files: Vec<ArchiveFile>,
  pub total_bytes: u64,
}

impl ArchiveManifest {
  /// Every payload entry name and its size.
  pub fn entries(&self) -> impl Iterator<Item = (String, u64)> + '_ {
    self
      .files
      .iter()
      .map(|file| (format!("{SNAPSHOT_PREFIX}{}", file.name), file.size_bytes))
      .chain(
        self
          .avd_files
          .iter()
          .map(|file| (format!("{AVD_PREFIX}{}", file.name), file.size_bytes)),
      )
  }
}

/// One reason an archive cannot import, or a difference worth showing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "field", rename_all = "camelCase")]
pub enum Mismatch {
  #[serde(rename_all = "camelCase")]
  Format { expected: u32, found: u32 },
  /// The system image the device boots is not installed here.
  #[serde(rename_all = "camelCase")]
  SystemImage { path: String },
  /// There is no SDK to check against or to boot with.
  NoSdk,
  /// The archive came from another emulator version. The emulator may refuse
  /// the snapshot; the device still boots.
  #[serde(rename_all = "camelCase")]
  Emulator { expected: String, found: String },
}

impl Mismatch {
  /// A sentence that names the problem and what to do.
  pub fn describe(&self) -> String {
    match self {
      Self::Format { found: 1, .. } => {
        "This archive is from an older EmuFleet and has no disk state, so its snapshot cannot \
         load. Export the snapshot again."
          .to_string()
      }
      Self::Format { expected, found } => format!(
        "The archive is in format {found}, and this version of EmuFleet reads format {expected}."
      ),
      Self::SystemImage { path } => {
        format!("The system image {path} is not installed. Install it, then import again.")
      }
      Self::NoSdk => {
        "No Android SDK is installed, so the device cannot boot. Finish setup first.".to_string()
      }
      Self::Emulator { expected, found } => format!(
        "The snapshot was taken with emulator {expected}; this machine has {found}. The device \
         imports, but the snapshot may not load."
      ),
    }
  }
}

/// Whether an archive can be imported, and everything that differs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Compatibility {
  pub compatible: bool,
  /// Problems that stop an import.
  pub blocking: Vec<Mismatch>,
  /// Differences worth showing but not worth refusing over.
  pub warnings: Vec<Mismatch>,
}

impl Compatibility {
  /// Every blocking reason as one message. Empty when compatible.
  pub fn refusal(&self) -> String {
    self
      .blocking
      .iter()
      .map(Mismatch::describe)
      .collect::<Vec<_>>()
      .join(" ")
  }
}

/// What the importing machine has.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Host {
  pub sdk_root: Option<PathBuf>,
  pub emulator_version: Option<String>,
}

/// Decide whether an archive can be imported here. Pure but for the one
/// `is_dir` on the system image.
pub fn check_compatibility(manifest: &ArchiveManifest, host: &Host) -> Compatibility {
  let mut blocking = Vec::new();
  let mut warnings = Vec::new();

  if manifest.format != ARCHIVE_FORMAT {
    blocking.push(Mismatch::Format {
      expected: ARCHIVE_FORMAT,
      found: manifest.format,
    });
  }
  match &host.sdk_root {
    None => blocking.push(Mismatch::NoSdk),
    Some(root) => {
      if manifest.format == ARCHIVE_FORMAT && !system_image_installed(root, &manifest.system_image)
      {
        blocking.push(Mismatch::SystemImage {
          path: manifest.system_image.clone(),
        });
      }
    }
  }
  if let (Some(expected), Some(found)) = (&manifest.emulator_version, &host.emulator_version)
    && expected != found
  {
    warnings.push(Mismatch::Emulator {
      expected: expected.clone(),
      found: found.clone(),
    });
  }

  Compatibility {
    compatible: blocking.is_empty(),
    blocking,
    warnings,
  }
}

fn system_image_installed(sdk_root: &Path, system_image: &str) -> bool {
  let Some(relative) = safe_relative_path(system_image.trim_end_matches(['/', '\\'])) else {
    return false;
  };
  sdk_root.join(relative).is_dir()
}

/// The recorded subset of `config.ini`.
pub fn hardware_from_ini(ini: &IniFile) -> BTreeMap<String, String> {
  RECORDED_HARDWARE_KEYS
    .iter()
    .filter_map(|key| ini.get(key).map(|v| ((*key).to_string(), v.to_string())))
    .collect()
}

/// Where one archive entry goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryTarget {
  /// A file of the snapshot directory.
  Snapshot(String),
  /// A file of the AVD directory, relative to it.
  Avd(PathBuf),
}

/// A relative path made only of plain names, or `None`.
///
/// Rejects absolute paths, `..`, `.`, empty parts, Windows separators and NUL,
/// so an entry can never land outside the directory it is unpacked into.
pub fn safe_relative_path(path: &str) -> Option<PathBuf> {
  if path.is_empty() || path.contains('\\') || path.contains('\0') || path.starts_with('/') {
    return None;
  }
  let mut out = PathBuf::new();
  for part in path.split('/') {
    if part.is_empty() || part == "." || part == ".." {
      return None;
    }
    out.push(part);
  }
  // A drive prefix such as `C:` parses as a normal name on Unix; refuse it on
  // every host.
  if out
    .components()
    .any(|component| !matches!(component, Component::Normal(_)))
    || path.contains(':')
  {
    return None;
  }
  Some(out)
}

/// Map an archive entry name to the file it may be written to, or `None`.
///
/// The snapshot directory is flat. The AVD part may nest
/// (`modem_simulator/...`) but may not reach `snapshots/`, which only the
/// snapshot part writes.
pub fn archive_entry_target(name: &str) -> Option<EntryTarget> {
  if let Some(rest) = name.strip_prefix(SNAPSHOT_PREFIX) {
    let path = safe_relative_path(rest)?;
    return (path.components().count() == 1).then(|| EntryTarget::Snapshot(rest.to_string()));
  }
  let rest = name.strip_prefix(AVD_PREFIX)?;
  let path = safe_relative_path(rest)?;
  let first = path.components().next()?.as_os_str().to_string_lossy();
  if first.eq_ignore_ascii_case(super::store::SNAPSHOTS_DIR) {
    return None;
  }
  Some(EntryTarget::Avd(path))
}

/// Move the paths in a snapshot's `hardware.ini` to the new AVD. Pure.
///
/// The file is the hardware config the snapshot was saved under, and it names
/// the source AVD's directory, its name and the source SDK. Each `(from, to)`
/// prefix is replaced in every value, and `avd.name` and `avd.id` become the
/// new AVD name. Key order and every other line stay as they were.
pub fn rewrite_hardware_ini(body: &str, moves: &[(String, String)], new_avd_name: &str) -> String {
  let mut out = String::with_capacity(body.len());
  for line in body.split_inclusive('\n') {
    let (content, ending) = match line.strip_suffix('\n') {
      Some(content) => (content, "\n"),
      None => (line, ""),
    };
    let Some((key, value)) = content.split_once('=') else {
      out.push_str(line);
      continue;
    };
    let name = key.trim();
    if name == "avd.name" || name == "avd.id" {
      out.push_str(&format!("{key}= {new_avd_name}{ending}"));
      continue;
    }
    let mut value = value.to_string();
    for (from, to) in moves {
      if !from.is_empty() && value.contains(from.as_str()) {
        value = value.replace(from.as_str(), to);
      }
    }
    out.push_str(&format!("{key}={value}{ending}"));
  }
  out
}

/// Refuse a manifest that cannot describe a real export.
pub fn validate_manifest(manifest: &ArchiveManifest) -> Result<(), SnapshotError> {
  super::policy::validate_snapshot_name(&manifest.snapshot_name).map_err(SnapshotError::invalid)?;
  for (name, _) in manifest.entries() {
    if archive_entry_target(&name).is_none() {
      return Err(SnapshotError::invalid(format!(
        "The archive lists a file at \"{name}\", which is outside the device."
      )));
    }
  }
  let listed: u64 = manifest
    .entries()
    .map(|(_, size)| size)
    .fold(0u64, u64::saturating_add);
  if listed != manifest.total_bytes {
    return Err(SnapshotError::invalid(
      "The archive's file list does not add up to its total size.",
    ));
  }
  if manifest.format == ARCHIVE_FORMAT && !manifest.avd_files.iter().any(|f| f.name == "config.ini")
  {
    return Err(SnapshotError::new(
      SnapshotErrorKind::Invalid,
      "The archive has no config.ini, so it cannot make a device.",
    ));
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  pub fn manifest() -> ArchiveManifest {
    ArchiveManifest {
      format: ARCHIVE_FORMAT,
      exported_at: "2026-04-15T23:06:27+00:00".to_string(),
      snapshot_name: "signed-in".to_string(),
      source_device: "Pixel 9a".to_string(),
      source_avd: "emufleet_a".to_string(),
      source_avd_dir: "/old/devices/emufleet_a.avd".to_string(),
      source_sdk_root: "/old/sdk".to_string(),
      preset_id: "pixel-9a".to_string(),
      api_level: 36,
      abi: "arm64-v8a".to_string(),
      tag: "google_apis".to_string(),
      system_image: "system-images/android-36/google_apis/arm64-v8a/".to_string(),
      hardware: BTreeMap::new(),
      emulator_version: Some("36.2.12.0".to_string()),
      files: vec![ArchiveFile {
        name: "ram.bin".to_string(),
        size_bytes: 10,
      }],
      avd_files: vec![ArchiveFile {
        name: "config.ini".to_string(),
        size_bytes: 5,
      }],
      total_bytes: 15,
    }
  }

  fn host_with_image(temp: &Path) -> Host {
    std::fs::create_dir_all(temp.join("system-images/android-36/google_apis/arm64-v8a"))
      .expect("mkdir");
    Host {
      sdk_root: Some(temp.to_path_buf()),
      emulator_version: Some("36.2.12.0".to_string()),
    }
  }

  #[test]
  fn an_archive_whose_system_image_is_installed_is_compatible() {
    let temp = tempfile::tempdir().expect("tempdir");
    let check = check_compatibility(&manifest(), &host_with_image(temp.path()));
    assert!(check.compatible, "{check:?}");
    assert!(check.warnings.is_empty());
  }

  #[test]
  fn a_missing_system_image_blocks_and_names_the_image() {
    let temp = tempfile::tempdir().expect("tempdir");
    let host = Host {
      sdk_root: Some(temp.path().to_path_buf()),
      emulator_version: None,
    };
    let check = check_compatibility(&manifest(), &host);
    assert!(!check.compatible);
    assert!(
      check.refusal().contains("android-36"),
      "{}",
      check.refusal()
    );
  }

  #[test]
  fn an_old_archive_without_disk_state_is_refused_with_the_reason() {
    let temp = tempfile::tempdir().expect("tempdir");
    let mut old = manifest();
    old.format = 1;
    let check = check_compatibility(&old, &host_with_image(temp.path()));
    assert!(!check.compatible);
    assert!(
      check.refusal().contains("no disk state"),
      "{}",
      check.refusal()
    );
  }

  #[test]
  fn no_sdk_blocks_and_another_emulator_only_warns() {
    let check = check_compatibility(&manifest(), &Host::default());
    assert_eq!(check.blocking, vec![Mismatch::NoSdk]);

    let temp = tempfile::tempdir().expect("tempdir");
    let mut host = host_with_image(temp.path());
    host.emulator_version = Some("37.1.0".to_string());
    let check = check_compatibility(&manifest(), &host);
    assert!(check.compatible);
    assert_eq!(check.warnings.len(), 1);
  }

  #[test]
  fn a_system_image_path_cannot_leave_the_sdk() {
    let temp = tempfile::tempdir().expect("tempdir");
    let mut hostile = manifest();
    hostile.system_image = "../../etc".to_string();
    assert!(!check_compatibility(&hostile, &host_with_image(temp.path())).compatible);
  }

  #[test]
  fn snapshot_entries_are_flat_and_avd_entries_may_nest() {
    assert_eq!(
      archive_entry_target("snapshot/ram.bin"),
      Some(EntryTarget::Snapshot("ram.bin".to_string()))
    );
    assert_eq!(
      archive_entry_target("avd/modem_simulator/iccprofile.xml"),
      Some(EntryTarget::Avd(PathBuf::from(
        "modem_simulator/iccprofile.xml"
      )))
    );
    assert_eq!(archive_entry_target(MANIFEST_ENTRY), None);
    assert_eq!(archive_entry_target("snapshot/nested/file"), None);
  }

  #[test]
  fn a_hostile_entry_cannot_escape_or_reach_snapshots() {
    for hostile in [
      "snapshot/../../../etc/passwd",
      "snapshot/..",
      "snapshot/",
      "snapshot/a\\b",
      "avd/../config.ini",
      "avd//config.ini",
      "avd/./config.ini",
      "avd/snapshots/x/ram.bin",
      "avd/SNAPSHOTS/x",
      "avd/C:/x",
      "/etc/passwd",
      "../avd/config.ini",
      "avd/",
    ] {
      assert_eq!(
        archive_entry_target(hostile),
        None,
        "should have refused {hostile:?}"
      );
    }
  }

  #[test]
  fn hardware_ini_paths_move_to_the_new_avd() {
    let body = "avd.name = emufleet_a\navd.id = emufleet_a\n\
                disk.dataPartition.path = /old/devices/emufleet_a.avd/userdata-qemu.img\n\
                kernel.path = /old/sdk/system-images/android-36/kernel-ranchu\n\
                hw.ramSize = 4096\n";
    let moves = vec![
      (
        "/old/devices/emufleet_a.avd".to_string(),
        "/new/emufleet_b.avd".to_string(),
      ),
      ("/old/sdk".to_string(), "/new/sdk".to_string()),
    ];
    let out = rewrite_hardware_ini(body, &moves, "emufleet_b");
    assert!(out.contains("avd.name = emufleet_b\n"), "{out}");
    assert!(out.contains("avd.id = emufleet_b\n"), "{out}");
    assert!(
      out.contains("disk.dataPartition.path = /new/emufleet_b.avd/userdata-qemu.img"),
      "{out}"
    );
    assert!(
      out.contains("kernel.path = /new/sdk/system-images"),
      "{out}"
    );
    assert!(out.contains("hw.ramSize = 4096\n"), "{out}");
  }

  #[test]
  fn a_manifest_must_add_up_and_stay_inside_the_device() {
    assert!(validate_manifest(&manifest()).is_ok());

    let mut short = manifest();
    short.total_bytes = 1;
    assert!(validate_manifest(&short).is_err());

    let mut escaping = manifest();
    escaping.avd_files.push(ArchiveFile {
      name: "../x".to_string(),
      size_bytes: 0,
    });
    assert!(validate_manifest(&escaping).is_err());

    let mut no_config = manifest();
    no_config.avd_files.clear();
    no_config.total_bytes = 10;
    assert!(validate_manifest(&no_config).is_err());
  }

  #[test]
  fn a_mismatch_serialises_with_a_tag_the_frontend_can_branch_on() {
    let json = serde_json::to_string(&Mismatch::SystemImage {
      path: "x".to_string(),
    })
    .expect("serialize");
    assert!(json.contains("\"field\":\"systemImage\""), "{json}");
  }
}
