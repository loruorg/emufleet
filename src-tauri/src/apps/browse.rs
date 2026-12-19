//! List one folder on the device, for the file picker in the Files section.
//!
//! `ls -1ApL` prints one name per line, marks folders with a trailing `/`,
//! and follows links so `/sdcard` opens like the folder it is. Two cases
//! needed care:
//!
//! - **A file path.** `ls -1ApL /sdcard/a.txt` prints `/sdcard/a.txt`. The UI
//!   used to drop that line, because a name cannot hold a `/`, and showed
//!   "folder empty". A listing of a file now says it is a file, and the
//!   picker opens its folder and selects it.
//! - **A long folder.** The output is cut at [`MAX_ENTRIES`] and when the
//!   capture itself is cut, and the listing says so.

use super::AppsError;
use crate::adb::serial::Serial;
use crate::adb::shell::{self, Quoting};
use crate::adb::transfer::validate_remote_path;
use crate::adb::{Adb, SHELL_TIMEOUT};

/// The most entries one listing returns.
pub const MAX_ENTRIES: usize = 5_000;

/// One name in a folder.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FolderEntry {
  pub name: String,
  pub folder: bool,
}

/// What a path on the device holds.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Listing {
  /// A folder, folders first, then by name.
  Folder {
    path: String,
    entries: Vec<FolderEntry>,
    /// True when not every entry is in `entries`.
    truncated: bool,
  },
  /// The path is a file in `folder`.
  File { path: String, folder: String },
  /// The path cannot be read; `reason` is what the device said.
  Unreadable { path: String, reason: String },
}

/// The folder that holds a path, POSIX style. Pure.
pub fn parent_of(path: &str) -> String {
  let trimmed = path.trim_end_matches('/');
  match trimmed.rsplit_once('/') {
    Some(("", _)) | None => "/".to_string(),
    Some((parent, _)) => parent.to_string(),
  }
}

/// Read `ls -1ApL PATH` output. Pure.
pub fn parse_listing(path: &str, stdout: &str, stderr: &str, exit_ok: bool, cut: bool) -> Listing {
  let path = normalize(path);
  let lines: Vec<&str> = stdout
    .lines()
    .map(str::trim)
    .filter(|line| !line.is_empty())
    .collect();
  if lines.is_empty() && !exit_ok {
    let reason = stderr.trim();
    return Listing::Unreadable {
      path,
      reason: if reason.is_empty() {
        "The device did not say why.".to_string()
      } else {
        reason.to_string()
      },
    };
  }
  // A file lists as its own path: the only line, with a `/` inside a name.
  if let [only] = lines.as_slice()
    && !only.ends_with('/')
    && only.contains('/')
  {
    return Listing::File {
      path: only.to_string(),
      folder: parent_of(only),
    };
  }
  let mut entries: Vec<FolderEntry> = lines
    .iter()
    .map(|line| FolderEntry {
      name: line.trim_end_matches('/').to_string(),
      folder: line.ends_with('/'),
    })
    .filter(|entry| !entry.name.is_empty() && !entry.name.contains('/'))
    .collect();
  entries.sort_by(|a, b| b.folder.cmp(&a.folder).then_with(|| a.name.cmp(&b.name)));
  let truncated = cut || entries.len() > MAX_ENTRIES;
  entries.truncate(MAX_ENTRIES);
  Listing::Folder {
    path,
    entries,
    truncated,
  }
}

fn normalize(path: &str) -> String {
  let trimmed = path.trim().trim_end_matches('/');
  if trimmed.is_empty() {
    "/".to_string()
  } else {
    trimmed.to_string()
  }
}

/// List a path on the device.
pub async fn list(adb: &Adb, serial: &Serial, path: &str) -> Result<Listing, AppsError> {
  validate_remote_path(path)?;
  if !path.trim().starts_with('/') {
    return Err(AppsError::Rejected(format!(
      "{path:?} is not an absolute path on the device. Use something like /sdcard/Download."
    )));
  }
  let args = vec!["ls".to_string(), "-1ApL".to_string(), normalize(path)];
  let captured = shell::run(adb, serial, &args, Quoting::Quoted, SHELL_TIMEOUT).await?;
  Ok(parse_listing(
    path,
    &captured.stdout_text(),
    &String::from_utf8_lossy(&captured.stderr),
    captured.success(),
    captured.truncated,
  ))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_folder_lists_folders_first_then_names() {
    let listing = parse_listing(
      "/sdcard/",
      "b.txt\nMusic/\na.txt\nDownload/\n",
      "",
      true,
      false,
    );
    let Listing::Folder {
      path,
      entries,
      truncated,
    } = listing
    else {
      panic!("a folder: {listing:?}");
    };
    assert_eq!(path, "/sdcard");
    let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(names, vec!["Download", "Music", "a.txt", "b.txt"]);
    assert!(entries[0].folder);
    assert!(!truncated);
  }

  /// The bug: a file path plus Enter showed "folder empty".
  #[test]
  fn a_file_path_lists_as_that_file_in_its_folder() {
    let listing = parse_listing(
      "/sdcard/Download/a.txt",
      "/sdcard/Download/a.txt\n",
      "",
      true,
      false,
    );
    assert_eq!(
      listing,
      Listing::File {
        path: "/sdcard/Download/a.txt".to_string(),
        folder: "/sdcard/Download".to_string(),
      }
    );
  }

  #[test]
  fn an_empty_folder_is_empty_and_a_missing_one_is_unreadable() {
    assert_eq!(
      parse_listing("/sdcard/Empty", "", "", true, false),
      Listing::Folder {
        path: "/sdcard/Empty".to_string(),
        entries: Vec::new(),
        truncated: false,
      }
    );
    let missing = parse_listing(
      "/sdcard/nope",
      "",
      "ls: /sdcard/nope: No such file or directory\n",
      false,
      false,
    );
    assert!(
      matches!(&missing, Listing::Unreadable { reason, .. } if reason.contains("No such file")),
      "{missing:?}"
    );
  }

  #[test]
  fn a_cut_capture_or_a_long_folder_says_it_is_truncated() {
    let Listing::Folder { truncated, .. } = parse_listing("/x", "a\n", "", true, true) else {
      panic!("a folder");
    };
    assert!(truncated);
    let many: String = (0..MAX_ENTRIES + 5).map(|n| format!("f{n}\n")).collect();
    let Listing::Folder {
      entries, truncated, ..
    } = parse_listing("/x", &many, "", true, false)
    else {
      panic!("a folder");
    };
    assert_eq!(entries.len(), MAX_ENTRIES);
    assert!(truncated);
  }

  #[test]
  fn the_parent_of_a_path_is_posix() {
    assert_eq!(parent_of("/sdcard/a.txt"), "/sdcard");
    assert_eq!(parent_of("/a"), "/");
    assert_eq!(parent_of("/"), "/");
    assert_eq!(parent_of("/sdcard/Music/"), "/sdcard");
  }
}
