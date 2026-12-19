//! Apps: installing APKs, managing packages, and moving files between the host
//! and a guest.
//!
//! This sits directly on top of [`crate::adb`] and adds nothing to the spawn
//! path: every process this module starts is an `adb` invocation built by
//! [`crate::adb::Adb`], which is itself built by
//! [`crate::runtime::proc::hidden_command`]. Nothing here calls
//! `std::process::Command::new` except for the one host-side tool `adb` does
//! not provide — `aapt2`, for reading an APK's manifest before it is installed
//! — and that goes through `hidden_command` too.
//!
//! # Layout
//!
//! - [`apk`] — everything host-side about an APK file: reading its manifest
//!   with `aapt2`, recognising a split-APK container, choosing which splits to
//!   install, and turning an `INSTALL_FAILED_*` code into a sentence.
//! - [`packages`] — the package manager verbs: list, describe, uninstall,
//!   clear, force-stop, launch, enable/disable.
//! - [`files`] — `push`, `pull`, and a one-way host→guest folder sync.
//! - [`sources`] — splitting the files of one drop into install sets.
//! - [`permissions`] — runtime permissions: read, grant, revoke.
//! - [`browse`] — one device folder, for the file picker.
//! - [`transfer`] — one push or pull: overwrite check, progress, stop.
//!
//! # What was measured, and where the brief was wrong
//!
//! Every claim below was captured on this machine against platform-tools
//! 36.0.0-13206524, build-tools 36.0.0 and a live `emulator-5554` running
//! `android-36/google_apis_playstore/arm64-v8a`.
//!
//! **`/sdcard` is case-INSENSITIVE, not case-sensitive.** The brief says guest
//! paths are case-sensitive. That is true of `/data`, and false of `/sdcard`,
//! which is where a shared folder actually lands:
//!
//! ```text
//! # /sdcard — FUSE
//! $ mkdir /sdcard/EmuFleetCase; echo hi > /sdcard/EmuFleetCase/File.txt
//! $ cat /sdcard/emufleetcase/file.txt      → hi          (resolved!)
//! $ cd /sdcard/EmuFleetCase; echo LOWER > file.txt; ls
//! -rw-rw---- … File.txt                                  (one file, overwritten)
//!
//! # /data/local/tmp — ext4
//! $ mkdir /data/local/tmp/EFCase; echo A > /data/local/tmp/EFCase/File.txt
//! $ cat /data/local/tmp/efcase/file.txt    → No such file or directory
//! $ cd /data/local/tmp/EFCase; echo B > file.txt; ls
//! -rw-rw-rw- … File.txt
//! -rw-rw-rw- … file.txt                                  (two files)
//! ```
//!
//! That is a silent data-loss hazard for a sync: two host files whose names
//! differ only in case collapse into one on `/sdcard`, and the second quietly
//! overwrites the first. [`files::case_collisions`] detects it in the plan and
//! [`files::plan_sync`] refuses to run rather than lose a file.
//!
//! **`chmod` is silently ignored under `/sdcard`.** Also captured: `chmod 700`
//! and `chmod +x` both exit 0 and change nothing, because the mount is
//! `/dev/fuse on /storage/emulated type fuse (rw,lazytime,nosuid,nodev,noexec,…)`.
//! The same `chmod 700` under `/data/local/tmp` works (`-rwx------`). A pushed
//! script cannot be made executable on `/sdcard` at all — the mount is
//! `noexec`. [`files::storage_note`] says so instead of letting the user
//! wonder.
//!
//! **`adb push` preserves the host mtime and creates missing parents.**
//! Captured: a host file with mtime `1787967262` arrived as
//! `10 1787967262 /sdcard/EmuFleetSync/deep/one.txt` in a directory that did
//! not exist beforehand. That is what makes size+mtime a trustworthy skip test
//! in [`files::plan_sync`], and it is the reason the default comparison is not
//! a checksum.

pub mod apk;
pub mod browse;
pub mod files;
pub mod install;
pub mod label;
pub mod packages;
pub mod permissions;
pub mod sources;
pub mod transfer;

use crate::adb::AdbError;
use crate::adb::serial::SerialError;
use std::fmt;

/// Everything this area can fail with.
///
/// Typed rather than stringly, and every variant carries the two things a
/// message needs to be actionable: **what was attempted** and **what the tool
/// said**. `AppsError::Failed { verb: "install", .. }` is not much better than
/// "failed", so nothing here produces one without a tool message inside it.
#[derive(Debug)]
pub enum AppsError {
  /// The `adb` layer refused, timed out, or the device answered badly.
  Adb(AdbError),
  /// A host-side file could not be read, parsed, or extracted.
  Apk { path: String, reason: String },
  /// A caller-supplied value was refused before anything was spawned.
  Rejected(String),
  /// Host-side IO that is not about an APK.
  Io(String),
  /// The device id did not name a record in `devices.json`.
  UnknownDevice(String),
}

impl fmt::Display for AppsError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Adb(e) => write!(f, "{e}"),
      Self::Apk { path, reason } => write!(f, "{path}: {reason}"),
      Self::Rejected(reason) => write!(f, "{reason}"),
      Self::Io(e) => write!(f, "{e}"),
      Self::UnknownDevice(id) => write!(
        f,
        "There is no device with the id {id:?}. It may have been deleted since this view was \
         opened."
      ),
    }
  }
}

impl std::error::Error for AppsError {}

impl From<AdbError> for AppsError {
  fn from(error: AdbError) -> Self {
    Self::Adb(error)
  }
}

impl From<SerialError> for AppsError {
  fn from(error: SerialError) -> Self {
    Self::Adb(AdbError::Serial(error))
  }
}

/// Commands hand the frontend a string, so this is the one conversion they need.
impl From<AppsError> for String {
  fn from(error: AppsError) -> Self {
    error.to_string()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_unknown_device_says_what_probably_happened() {
    let message = AppsError::UnknownDevice("abc".to_string()).to_string();
    assert!(message.contains("abc"), "{message}");
    assert!(message.contains("deleted"), "{message}");
  }

  #[test]
  fn an_adb_failure_keeps_the_tool_message() {
    let error: AppsError = AdbError::Failed {
      verb: "install".to_string(),
      code: Some(1),
      message: "Failure [INSTALL_FAILED_NO_MATCHING_ABIS]".to_string(),
    }
    .into();
    let message = error.to_string();
    assert!(message.contains("install"), "{message}");
    assert!(
      message.contains("INSTALL_FAILED_NO_MATCHING_ABIS"),
      "{message}"
    );
  }

  #[test]
  fn a_serial_failure_survives_the_double_conversion() {
    let error: AppsError = SerialError::WrongAvd {
      serial: "emulator-5554".to_string(),
      expected: "a".to_string(),
      found: "b".to_string(),
    }
    .into();
    let message: String = error.into();
    assert!(message.contains("emulator-5554"), "{message}");
    assert!(
      message.contains("nothing was done") || message.contains("nothing"),
      "{message}"
    );
  }

  #[test]
  fn an_apk_error_names_the_file_it_could_not_read() {
    let message = AppsError::Apk {
      path: "/tmp/a.apks".to_string(),
      reason: "not a ZIP archive".to_string(),
    }
    .to_string();
    assert!(message.contains("/tmp/a.apks"), "{message}");
    assert!(message.contains("not a ZIP archive"), "{message}");
  }
}
