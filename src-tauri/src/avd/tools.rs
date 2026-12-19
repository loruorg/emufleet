//! Locating the host-side disk tools the emulator package already ships.
//!
//! EmuFleet never needs to download `qemu-img` or e2fsprogs: the `emulator`
//! package it already installs carries them. AOSP's
//! `System::findBundledExecutable` resolves them in a fixed order, and this
//! module reimplements exactly that order so a layout change on one platform
//! does not silently fall through to a `PATH` binary of a different version.
//!
//! Verified on this machine against
//! `~/Library/Android/sdk/emulator` (emulator 36.x, `qemu-img version 2.12.0`):
//!
//! ```text
//! <emulator>/qemu-img          <- the root, NOT qemu/<host>/
//! <emulator>/bin64/e2fsck
//! <emulator>/bin64/resize2fs
//! <emulator>/bin64/tune2fs
//! <emulator>/bin64/mkfs.ext4
//! ```
//!
//! Nothing here shells out, so a path containing a space (the default devices
//! directory on macOS lives under `Application Support`) needs no quoting:
//! every caller passes the resolved [`PathBuf`] to
//! `crate::runtime::proc::hidden_command` or
//! `Command::arg`, which hand the bytes to `execve` directly rather than to a
//! shell. The tests below pin that.

use std::path::{Path, PathBuf};

/// The executable suffix for the host.
const EXE_SUFFIX: &str = if cfg!(target_os = "windows") {
  ".exe"
} else {
  ""
};

/// The emulator package directory inside an Android SDK.
pub fn emulator_dir(sdk_path: &Path) -> PathBuf {
  sdk_path.join("emulator")
}

/// Every directory `System::findBundledExecutable` searches, in its order.
///
/// The `bin/` fallback is Windows-x86_64-only in AOSP; adding it elsewhere
/// would let a stale 32-bit copy win on a platform where the real binary lives
/// in `bin64/`.
fn search_dirs(emulator_dir: &Path) -> Vec<PathBuf> {
  let mut dirs = vec![emulator_dir.to_path_buf(), emulator_dir.join("bin64")];
  if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
    dirs.push(emulator_dir.join("bin"));
  }
  dirs
}

/// Resolve a bundled executable by its bare name (no extension).
pub fn find_bundled_executable(emulator_dir: &Path, name: &str) -> Option<PathBuf> {
  let file_name = format!("{name}{EXE_SUFFIX}");
  search_dirs(emulator_dir)
    .into_iter()
    .map(|dir| dir.join(&file_name))
    .find(|candidate| candidate.is_file())
}

fn require(emulator_dir: &Path, name: &str) -> Result<PathBuf, String> {
  find_bundled_executable(emulator_dir, name).ok_or_else(|| {
    format!(
      "{name} is missing from the emulator package at {}. Reinstall the emulator to restore it.",
      emulator_dir.display()
    )
  })
}

/// `qemu-img`, which lives at the emulator root rather than under `qemu/`.
pub fn qemu_img(emulator_dir: &Path) -> Result<PathBuf, String> {
  require(emulator_dir, "qemu-img")
}

/// `e2fsck`, from the bundled e2fsprogs in `bin64/`.
pub fn e2fsck(emulator_dir: &Path) -> Result<PathBuf, String> {
  require(emulator_dir, "e2fsck")
}

/// `resize2fs`, from the bundled e2fsprogs in `bin64/`.
pub fn resize2fs(emulator_dir: &Path) -> Result<PathBuf, String> {
  require(emulator_dir, "resize2fs")
}

/// `tune2fs`, from the bundled e2fsprogs in `bin64/`.
pub fn tune2fs(emulator_dir: &Path) -> Result<PathBuf, String> {
  require(emulator_dir, "tune2fs")
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::fs;
  use tempfile::TempDir;

  fn touch(path: &Path) {
    if let Some(parent) = path.parent() {
      fs::create_dir_all(parent).expect("mkdir");
    }
    fs::write(path, b"#!/bin/sh\n").expect("write");
  }

  fn exe(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}{EXE_SUFFIX}"))
  }

  #[test]
  fn the_emulator_root_is_searched_before_bin64() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();
    touch(&exe(root, "qemu-img"));
    touch(&exe(&root.join("bin64"), "qemu-img"));
    assert_eq!(
      find_bundled_executable(root, "qemu-img"),
      Some(exe(root, "qemu-img"))
    );
  }

  #[test]
  fn bin64_is_the_fallback_and_is_where_e2fsprogs_actually_lives() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();
    for name in ["e2fsck", "resize2fs", "tune2fs"] {
      touch(&exe(&root.join("bin64"), name));
    }
    assert_eq!(
      e2fsck(root).expect("e2fsck"),
      exe(&root.join("bin64"), "e2fsck")
    );
    assert_eq!(
      resize2fs(root).expect("resize2fs"),
      exe(&root.join("bin64"), "resize2fs")
    );
    assert_eq!(
      tune2fs(root).expect("tune2fs"),
      exe(&root.join("bin64"), "tune2fs")
    );
  }

  #[test]
  fn a_missing_tool_names_itself_and_the_package_to_reinstall() {
    let dir = TempDir::new().expect("tempdir");
    let error = qemu_img(dir.path()).expect_err("must fail");
    assert!(error.contains("qemu-img"), "{error}");
    assert!(error.contains("Reinstall the emulator"), "{error}");
  }

  #[test]
  fn a_directory_with_the_tools_name_is_not_mistaken_for_the_tool() {
    let dir = TempDir::new().expect("tempdir");
    fs::create_dir_all(exe(dir.path(), "qemu-img")).expect("mkdir");
    assert_eq!(find_bundled_executable(dir.path(), "qemu-img"), None);
  }

  #[test]
  fn a_path_containing_a_space_resolves_unchanged() {
    // The macOS devices root is under "Application Support"; nothing here may
    // quote, escape or otherwise rewrite the path.
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path().join("Android Sdk").join("emulator");
    touch(&exe(&root, "qemu-img"));
    let found = qemu_img(&root).expect("qemu-img");
    assert_eq!(found, exe(&root, "qemu-img"));
    assert!(found.to_string_lossy().contains("Android Sdk"));
  }

  #[test]
  fn the_emulator_dir_hangs_off_the_sdk_root() {
    let sdk = Path::new("/opt/android sdk");
    assert_eq!(emulator_dir(sdk), Path::new("/opt/android sdk/emulator"));
  }

  #[test]
  fn the_windows_only_bin_fallback_is_not_searched_elsewhere() {
    let dir = TempDir::new().expect("tempdir");
    let dirs = search_dirs(dir.path());
    assert_eq!(dirs[0], dir.path());
    assert_eq!(dirs[1], dir.path().join("bin64"));
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
      assert_eq!(dirs.len(), 3);
      assert_eq!(dirs[2], dir.path().join("bin"));
    } else {
      assert_eq!(dirs.len(), 2);
    }
  }
}
