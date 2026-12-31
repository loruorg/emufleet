//! Paths in a guest, and the two ways `/sdcard` behaves unlike a normal
//! filesystem. `push` and `pull` are in [`crate::adb::transfer`], and the
//! folder that an emulator shares with the computer is in [`crate::folder`].
//!
//! # `/sdcard` is not `/data`, and the difference can lose a file
//!
//! Captured on this machine against `emulator-5554`:
//!
//! ```text
//! $ mount | grep storage/emulated
//! /dev/fuse on /storage/emulated type fuse (rw,lazytime,nosuid,nodev,noexec,noatime,…)
//! $ ls -ld /sdcard
//! lrw-r--r-- … /sdcard -> /storage/self/primary
//! ```
//!
//! **Case.** `/sdcard` is case-insensitive and case-preserving; `/data` is
//! case-sensitive:
//!
//! ```text
//! /sdcard:            /data/local/tmp:
//!   mkdir EmuFleetCase                mkdir EFCase
//!   echo hi > …/File.txt              echo A > …/File.txt
//!   cat …/emufleetcase/file.txt → hi  cat …/efcase/file.txt → No such file or directory
//!   echo LOWER > file.txt             echo B > file.txt
//!   ls → File.txt  (one file)         ls → File.txt, file.txt  (two files)
//! ```
//!
//! So a second push of `README.md` replaces a `Readme.md` that is there.
//!
//! **Permissions.** `chmod` under `/sdcard` exits 0 and changes nothing, and
//! the mount is `noexec`:
//!
//! ```text
//! /sdcard:                                  /data/local/tmp:
//!   chmod 700 …/File.txt → exit 0             chmod 700 …/File.txt → exit 0
//!   ls -l   → -rw-rw---- (unchanged)          ls -l   → -rwx------ (applied)
//!   chmod +x → still -rw-rw----
//! ```
//!
//! A pushed script therefore cannot be made executable on `/sdcard` at all.
//! [`storage_note`] says so rather than leaving the user to discover it.

/// Prefixes served by the FUSE storage daemon, which is case-insensitive and
/// ignores `chmod`.
///
/// `/sdcard` is a symlink to `/storage/self/primary`, and the emulated volume
/// is also reachable as `/storage/emulated/<user>` and `/mnt/user/<user>/…`,
/// all captured from `mount` and `ls -ld` on this device.
const FUSE_STORAGE_PREFIXES: &[&str] = &[
  "/sdcard",
  "/storage/emulated",
  "/storage/self/primary",
  "/mnt/user",
  "/mnt/runtime",
  "/mnt/androidwritable",
  "/mnt/installer",
];

/// True when a guest path lands on the FUSE storage volume. Pure.
pub fn is_fuse_storage_path(path: &str) -> bool {
  let path = path.trim_end_matches('/');
  FUSE_STORAGE_PREFIXES
    .iter()
    .any(|prefix| path == *prefix || path.starts_with(&format!("{prefix}/")))
}

/// What the user should know about the destination before they trust it.
///
/// `None` for an ordinary path. This is not decoration: without it, a user who
/// pushes a shell script to `/sdcard` and cannot run it has no way to find out
/// why, because every command involved exits 0.
pub fn storage_note(path: &str) -> Option<String> {
  is_fuse_storage_path(path).then(|| {
    "This is the emulated storage volume. It is case-insensitive, so two files whose names differ \
     only in case become one; chmod is accepted and then ignored; and the mount is noexec, so \
     nothing pushed here can be run."
      .to_string()
  })
}

/// Join a guest directory and a relative path, POSIX style. Pure.
///
/// Host separators are normalised, because a relative path computed on Windows
/// arrives as `sub\file.txt` and the device would treat the backslash as part
/// of the filename.
pub fn guest_join(dir: &str, relative: &str) -> String {
  let dir = dir.trim_end_matches('/');
  let relative = relative.replace('\\', "/");
  let relative = relative.trim_start_matches('/');
  format!("{dir}/{relative}")
}

#[cfg(test)]
mod tests {
  use super::*;

  /// `/sdcard` is a symlink to `/storage/self/primary`, and the FUSE mount also
  /// shows up as `/storage/emulated` and `/mnt/user/0/emulated` — all four
  /// captured from `mount` and `ls -ld` on this device.
  #[test]
  fn every_alias_of_the_emulated_volume_is_recognised() {
    for path in [
      "/sdcard",
      "/sdcard/",
      "/sdcard/Download/x",
      "/storage/emulated/0/Music",
      "/storage/self/primary/DCIM",
      "/mnt/user/0/emulated/0/x",
    ] {
      assert!(is_fuse_storage_path(path), "{path} is emulated storage");
    }
    for path in ["/data/local/tmp", "/system", "/sdcardish", "/", "/storage"] {
      assert!(!is_fuse_storage_path(path), "{path} is not");
    }
  }

  #[test]
  fn the_storage_note_names_all_three_surprises() {
    let note = storage_note("/sdcard/Download").expect("a note");
    assert!(note.contains("case-insensitive"), "{note}");
    assert!(note.contains("chmod"), "{note}");
    assert!(note.contains("noexec"), "{note}");
    assert_eq!(storage_note("/data/local/tmp"), None);
  }

  #[test]
  fn a_guest_path_is_joined_with_one_separator() {
    assert_eq!(guest_join("/sdcard/x", "a/b.txt"), "/sdcard/x/a/b.txt");
    assert_eq!(guest_join("/sdcard/x/", "a/b.txt"), "/sdcard/x/a/b.txt");
    assert_eq!(guest_join("/sdcard/x", "/a.txt"), "/sdcard/x/a.txt");
    assert_eq!(
      guest_join("/sdcard/x", "sub\\file.txt"),
      "/sdcard/x/sub/file.txt",
      "a relative path computed on Windows must not carry a backslash to the device"
    );
  }
}
