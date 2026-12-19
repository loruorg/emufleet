//! Locating EmuFleet's managed SDK and deciding whether it is usable.
//!
//! There is exactly **one** definition of "ready" here, and everything uses it.
//! Previously `sdk_present_at` required only the emulator binary while
//! `sdk_status` required emulator *and* adb, so the two disagreed: the UI could
//! show a ready SDK while every `adb` spawn failed with `NotFound`.

use crate::paths;
use serde::Serialize;
use std::path::{Path, PathBuf};

#[cfg(target_os = "windows")]
fn adb_bin() -> &'static str {
  "adb.exe"
}
#[cfg(not(target_os = "windows"))]
fn adb_bin() -> &'static str {
  "adb"
}

#[cfg(target_os = "windows")]
fn emulator_bin() -> &'static str {
  "emulator.exe"
}
#[cfg(not(target_os = "windows"))]
fn emulator_bin() -> &'static str {
  "emulator"
}

pub fn get_emulator_path(sdk: &Path) -> PathBuf {
  sdk.join("emulator").join(emulator_bin())
}

pub fn get_adb_path(sdk: &Path) -> PathBuf {
  sdk.join("platform-tools").join(adb_bin())
}

/// Which parts of a managed SDK are present.
///
/// The single source of truth for "is the SDK usable". Both binaries are
/// required: EmuFleet cannot start a device without `emulator`, and cannot talk
/// to one without `adb`.
#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
pub struct SdkReadiness {
  pub has_emulator: bool,
  pub has_adb: bool,
}

impl SdkReadiness {
  /// Inspect a candidate SDK root.
  pub fn inspect(path: &Path) -> Self {
    Self {
      has_emulator: get_emulator_path(path).is_file(),
      has_adb: get_adb_path(path).is_file(),
    }
  }

  /// The one definition of ready.
  pub fn is_ready(self) -> bool {
    self.has_emulator && self.has_adb
  }

  /// What is still missing, for a message the user can act on.
  pub fn missing(self) -> Vec<&'static str> {
    let mut missing = Vec::new();
    if !self.has_emulator {
      missing.push("emulator");
    }
    if !self.has_adb {
      missing.push("platform-tools (adb)");
    }
    missing
  }
}

/// True when `sdk_root` is a usable EmuFleet SDK: both the emulator and adb are
/// present. Java `cmdline-tools`/`sdkmanager`/`avdmanager` are deliberately not
/// required — EmuFleet replaces all three with native Rust (see
/// `sdk::repository`, `sdk::installer`, `avd_manager`).
pub fn sdk_present_at(path: &Path) -> bool {
  SdkReadiness::inspect(path).is_ready()
}

/// Locate EmuFleet's managed Android SDK. Returns the managed path **only if**
/// it has been bootstrapped — EmuFleet deliberately ignores Android Studio,
/// `ANDROID_HOME`, and other system installs so the app stays self-contained.
pub fn detect_sdk() -> Option<PathBuf> {
  let managed = paths::sdk_dir();
  sdk_present_at(&managed).then_some(managed)
}

/// The SDK a command acts on, whatever path the caller sent.
///
/// The frontend passes back the `sdk_path` it was given, and older builds kept
/// one in `config.json`. Neither may redirect EmuFleet at another SDK (the
/// pre-rename root, an Android Studio install, a deleted directory), so the
/// argument is only compared, never used.
pub fn managed_sdk_for(requested: &str) -> PathBuf {
  let managed = paths::sdk_dir();
  if !requested.trim().is_empty() && Path::new(requested) != managed {
    log::warn!(
      "ignoring SDK path {requested:?}: EmuFleet only uses its managed SDK at {}",
      managed.display()
    );
  }
  managed
}

/// The managed SDK path whether or not it is complete, plus its readiness.
/// Lets the UI say *what* is missing instead of only that something is.
pub fn managed_sdk_readiness() -> (PathBuf, SdkReadiness) {
  let managed = paths::sdk_dir();
  let readiness = SdkReadiness::inspect(&managed);
  (managed, readiness)
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::fs;
  use tempfile::TempDir;

  #[cfg(target_os = "windows")]
  const EMU: &str = "emulator.exe";
  #[cfg(not(target_os = "windows"))]
  const EMU: &str = "emulator";
  #[cfg(target_os = "windows")]
  const ADB: &str = "adb.exe";
  #[cfg(not(target_os = "windows"))]
  const ADB: &str = "adb";

  fn write_emulator(root: &Path) {
    let dir = root.join("emulator");
    fs::create_dir_all(&dir).expect("mkdir");
    fs::write(dir.join(EMU), b"#!/bin/sh\n").expect("write");
  }

  fn write_adb(root: &Path) {
    let dir = root.join("platform-tools");
    fs::create_dir_all(&dir).expect("mkdir");
    fs::write(dir.join(ADB), b"#!/bin/sh\n").expect("write");
  }

  #[test]
  fn empty_dir_is_not_an_sdk() {
    let dir = TempDir::new().expect("tempdir");
    assert!(!sdk_present_at(dir.path()));
    assert_eq!(
      SdkReadiness::inspect(dir.path()).missing(),
      vec!["emulator", "platform-tools (adb)"]
    );
  }

  #[test]
  fn a_complete_sdk_is_ready() {
    let dir = TempDir::new().expect("tempdir");
    write_emulator(dir.path());
    write_adb(dir.path());
    assert!(sdk_present_at(dir.path()));
    let readiness = SdkReadiness::inspect(dir.path());
    assert!(readiness.is_ready());
    assert!(readiness.missing().is_empty());
  }

  #[test]
  fn an_emulator_without_adb_is_not_ready() {
    // The exact disagreement this module now prevents: the old
    // `sdk_present_at` said yes here while `sdk_status` said no, so the UI
    // showed "ready" and every adb spawn failed with NotFound.
    let dir = TempDir::new().expect("tempdir");
    write_emulator(dir.path());
    assert!(!sdk_present_at(dir.path()));
    let readiness = SdkReadiness::inspect(dir.path());
    assert!(readiness.has_emulator);
    assert!(!readiness.has_adb);
    assert!(!readiness.is_ready());
    assert_eq!(readiness.missing(), vec!["platform-tools (adb)"]);
  }

  #[test]
  fn dir_with_only_platform_tools_is_not_an_sdk() {
    let dir = TempDir::new().expect("tempdir");
    write_adb(dir.path());
    assert!(!sdk_present_at(dir.path()));
    assert_eq!(
      SdkReadiness::inspect(dir.path()).missing(),
      vec!["emulator"]
    );
  }

  #[test]
  fn a_directory_named_like_the_binary_is_not_a_binary() {
    let dir = TempDir::new().expect("tempdir");
    fs::create_dir_all(dir.path().join("emulator").join(EMU)).expect("mkdir");
    fs::create_dir_all(dir.path().join("platform-tools").join(ADB)).expect("mkdir");
    assert!(
      !sdk_present_at(dir.path()),
      "a directory must not count as an executable"
    );
  }

  #[test]
  fn a_requested_sdk_path_never_overrides_the_managed_one() {
    let managed = paths::sdk_dir();
    for requested in [
      "",
      "/Users/u/Library/Android/sdk",
      "/Users/u/Library/Application Support/voidhum/sdk",
      managed.to_str().expect("utf-8"),
    ] {
      assert_eq!(managed_sdk_for(requested), managed, "{requested}");
    }
  }

  #[test]
  fn binary_paths_are_built_under_the_expected_subdirectories() {
    let root = Path::new("/emufleet/sdk");
    assert_eq!(get_emulator_path(root), root.join("emulator").join(EMU));
    assert_eq!(get_adb_path(root), root.join("platform-tools").join(ADB));
  }

  #[test]
  fn readiness_and_presence_never_disagree() {
    let dir = TempDir::new().expect("tempdir");
    for step in 0..3 {
      match step {
        1 => write_emulator(dir.path()),
        2 => write_adb(dir.path()),
        _ => {}
      }
      assert_eq!(
        sdk_present_at(dir.path()),
        SdkReadiness::inspect(dir.path()).is_ready(),
        "the two definitions diverged at step {step}"
      );
    }
    assert!(sdk_present_at(dir.path()));
  }
}
