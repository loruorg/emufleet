//! Files dropped on a device that are not apps: photos and videos go to the
//! shared folder the gallery reads, anything else to `Download`, and the
//! media scanner is told about each file.
//!
//! Measured on an API 34 image: a file that `adb push` writes under
//! `/sdcard` is in MediaStore at once, because the write goes through the
//! FUSE daemon that indexes it. Older images index only on a scan, so each
//! file also gets `MEDIA_SCANNER_SCAN_FILE`, which API 34 still accepts from
//! the shell (`Broadcast completed: result=0`).

use crate::adb::shell::{self, Quoting};
use crate::adb::transfer::{self as adb_transfer, PushOptions};
use crate::adb::{Adb, serial::Serial};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Serialize;
use std::path::Path;
use std::time::Duration;

/// Where shared storage is, for the shell user.
pub const STORAGE: &str = "/sdcard";

const SCAN_TIMEOUT: Duration = Duration::from_secs(15);

/// The most files one drop copies.
pub const MAX_FILES: usize = 200;

/// What a file is, for the folder it goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MediaKind {
  Image,
  Video,
  Other,
}

const IMAGE_EXTENSIONS: &[&str] = &[
  "jpg", "jpeg", "png", "gif", "webp", "heic", "heif", "avif", "bmp", "dng",
];
const VIDEO_EXTENSIONS: &[&str] = &["mp4", "m4v", "mov", "3gp", "3g2", "webm", "mkv"];
/// The app installer takes these. A drop that has them installs them, and
/// they are not copied.
const APP_EXTENSIONS: &[&str] = &["apk", "apks", "xapk", "apkm"];

/// Name starts that cameras give their files.
const CAMERA_PREFIXES: &[&str] = &["IMG_", "VID_", "PXL_", "DSC", "MVIMG_", "DJI_", "GOPR"];

fn extension(name: &str) -> Option<String> {
  Path::new(name)
    .extension()
    .and_then(|ext| ext.to_str())
    .map(str::to_ascii_lowercase)
}

/// The kind of a file, by its name. Pure.
pub fn kind_of(name: &str) -> MediaKind {
  match extension(name) {
    Some(ext) if IMAGE_EXTENSIONS.contains(&ext.as_str()) => MediaKind::Image,
    Some(ext) if VIDEO_EXTENSIONS.contains(&ext.as_str()) => MediaKind::Video,
    _ => MediaKind::Other,
  }
}

/// True for a file the app installer takes. Pure.
pub fn is_app(name: &str) -> bool {
  extension(name).is_some_and(|ext| APP_EXTENSIONS.contains(&ext.as_str()))
}

/// The shared folder a file goes to, under [`STORAGE`]: a photo or video with
/// a camera's name to `DCIM/Camera`, other photos to `Pictures`, other
/// videos to `Movies`, anything else to `Download`. Pure.
pub fn folder_for(name: &str) -> &'static str {
  let kind = kind_of(name);
  let camera = CAMERA_PREFIXES
    .iter()
    .any(|prefix| name.to_ascii_uppercase().starts_with(prefix));
  match kind {
    MediaKind::Image | MediaKind::Video if camera => "DCIM/Camera",
    MediaKind::Image => "Pictures",
    MediaKind::Video => "Movies",
    MediaKind::Other => "Download",
  }
}

/// One file to copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportItem {
  pub path: String,
  pub name: String,
  pub kind: MediaKind,
  /// Where it lands on the device.
  pub remote: String,
}

/// A path of the drop that is not copied, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Skipped {
  pub path: String,
  pub reason: String,
}

/// What a drop copies.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPlan {
  pub items: Vec<ImportItem>,
  pub skipped: Vec<Skipped>,
}

/// Plan the copy of dropped host paths. `is_file` says which paths are
/// files, so the plan is testable without a disk. Apps and folders are left
/// out: the installer takes apps, and a folder is not one photo. Pure.
pub fn plan(paths: &[String], is_file: impl Fn(&Path) -> bool) -> ImportPlan {
  let mut out = ImportPlan::default();
  for path in paths {
    let host = Path::new(path);
    let Some(name) = host.file_name().and_then(|name| name.to_str()) else {
      out.skipped.push(Skipped {
        path: path.clone(),
        reason: "The file name cannot be read.".to_string(),
      });
      continue;
    };
    if is_app(name) {
      continue;
    }
    if !is_file(host) {
      out.skipped.push(Skipped {
        path: path.clone(),
        reason: "Only files are copied, not folders.".to_string(),
      });
      continue;
    }
    if name.starts_with('-') || name.chars().any(char::is_control) {
      out.skipped.push(Skipped {
        path: path.clone(),
        reason: "The device cannot take this file name.".to_string(),
      });
      continue;
    }
    if out.items.len() >= MAX_FILES {
      out.skipped.push(Skipped {
        path: path.clone(),
        reason: format!("One drop copies at most {MAX_FILES} files."),
      });
      continue;
    }
    out.items.push(ImportItem {
      path: path.clone(),
      name: name.to_string(),
      kind: kind_of(name),
      remote: format!("{STORAGE}/{}/{name}", folder_for(name)),
    });
  }
  out
}

/// Characters a `file://` URI must escape: all but the unreserved ones and
/// the path separator.
const URI_PATH: &AsciiSet = &NON_ALPHANUMERIC
  .remove(b'/')
  .remove(b'-')
  .remove(b'_')
  .remove(b'.')
  .remove(b'~');

/// The scan command for a file on the device. Pure.
pub fn scan_args(remote: &str) -> Vec<String> {
  let uri = format!("file://{}", utf8_percent_encode(remote, URI_PATH));
  [
    "am",
    "broadcast",
    "-a",
    "android.intent.action.MEDIA_SCANNER_SCAN_FILE",
    "-d",
    &uri,
  ]
  .iter()
  .map(ToString::to_string)
  .collect()
}

/// How one file went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Copied {
  pub path: String,
  pub remote: String,
  pub kind: MediaKind,
  /// The reason it failed, or `None` when it is on the device.
  pub error: Option<String>,
}

/// Copy the planned files to one device and scan each one.
pub async fn import(adb: &Adb, serial: &Serial, plan: &ImportPlan) -> Vec<Copied> {
  let mut out = Vec::with_capacity(plan.items.len());
  for item in &plan.items {
    let pushed = adb_transfer::push(
      adb,
      serial,
      Path::new(&item.path),
      &item.remote,
      PushOptions::default(),
    )
    .await;
    let error = match pushed {
      Ok(_) => {
        let scan = shell::run(
          adb,
          serial,
          &scan_args(&item.remote),
          Quoting::Quoted,
          SCAN_TIMEOUT,
        )
        .await;
        if let Err(error) = scan {
          // The file is there. Only an old image needs the scan to show it.
          log::warn!("media scan of {} failed: {error}", item.remote);
        }
        None
      }
      Err(error) => Some(error.to_string()),
    };
    out.push(Copied {
      path: item.path.clone(),
      remote: item.remote.clone(),
      kind: item.kind,
      error,
    });
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn each_kind_goes_to_its_shared_folder() {
    assert_eq!(folder_for("beach.jpg"), "Pictures");
    assert_eq!(folder_for("Diagram.PNG"), "Pictures");
    assert_eq!(folder_for("clip.mp4"), "Movies");
    assert_eq!(folder_for("talk.MOV"), "Movies");
    assert_eq!(folder_for("IMG_2041.HEIC"), "DCIM/Camera");
    assert_eq!(folder_for("PXL_20261219_101500.mp4"), "DCIM/Camera");
    assert_eq!(folder_for("img_0001.jpg"), "DCIM/Camera");
    assert_eq!(folder_for("report.pdf"), "Download");
    assert_eq!(folder_for("IMG_notes.txt"), "Download");
    assert_eq!(folder_for("no-extension"), "Download");
  }

  #[test]
  fn apps_are_left_to_the_installer_and_folders_are_skipped() {
    let paths = vec![
      "/home/a/app.apk".to_string(),
      "/home/a/bundle.XAPK".to_string(),
      "/home/a/photos".to_string(),
      "/home/a/beach.jpg".to_string(),
      "/home/a/notes.txt".to_string(),
    ];
    let plan = plan(&paths, |path| path.extension().is_some());
    let remotes: Vec<&str> = plan.items.iter().map(|item| item.remote.as_str()).collect();
    assert_eq!(
      remotes,
      ["/sdcard/Pictures/beach.jpg", "/sdcard/Download/notes.txt"]
    );
    assert_eq!(plan.skipped.len(), 1);
    assert_eq!(plan.skipped[0].path, "/home/a/photos");
  }

  #[test]
  fn a_name_adb_would_misread_is_skipped() {
    let plan = plan(&["/tmp/-rf.jpg".to_string()], |_| true);
    assert!(plan.items.is_empty());
    assert_eq!(plan.skipped.len(), 1);
  }

  #[test]
  fn one_drop_has_a_ceiling() {
    let paths: Vec<String> = (0..MAX_FILES + 3)
      .map(|i| format!("/tmp/{i}.png"))
      .collect();
    let plan = plan(&paths, |_| true);
    assert_eq!(plan.items.len(), MAX_FILES);
    assert_eq!(plan.skipped.len(), 3);
  }

  #[test]
  fn the_scan_names_the_file_as_an_escaped_uri() {
    let args = scan_args("/sdcard/Pictures/Beach day #1.jpg");
    assert_eq!(
      args.last().map(String::as_str),
      Some("file:///sdcard/Pictures/Beach%20day%20%231.jpg")
    );
    assert_eq!(
      args[..5],
      [
        "am",
        "broadcast",
        "-a",
        "android.intent.action.MEDIA_SCANNER_SCAN_FILE",
        "-d"
      ]
    );
  }
}
