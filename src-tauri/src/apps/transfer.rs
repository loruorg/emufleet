//! One push or pull from the Files section.
//!
//! Three things the bare `adb push` and `adb pull` do not do:
//!
//! - **Ask before an overwrite.** Both replace an existing file without a
//!   word. [`push_target`] and [`pull_target`] find where the copy lands, and
//!   the command refuses a path that exists until the user says yes.
//! - **Report progress.** adb prints nothing on a pipe until it is done, so
//!   [`watch`] reads the size of the copy as it grows and emits
//!   [`EVENT_TRANSFER_PROGRESS`].
//! - **Stop.** Each device has one transfer id ([`transfer_id`]), which
//!   [`crate::adb::transfer::stop`] ends.

use crate::adb::Adb;
use crate::adb::serial::Serial;
use crate::adb::transfer::{self, RemoteKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter};

/// Emitted about every second while a push or pull runs.
pub const EVENT_TRANSFER_PROGRESS: &str = "file-transfer-progress";

const POLL: Duration = Duration::from_secs(1);

/// How far one transfer is.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct TransferProgress {
  pub device_id: String,
  pub bytes: u64,
  /// `None` when the size could not be read first.
  pub total: Option<u64>,
}

/// The id of a device's transfer from the Files section.
pub fn transfer_id(device_id: &str) -> String {
  format!("files:{device_id}")
}

/// The last part of a host or device path.
fn leaf(path: &str) -> &str {
  path
    .trim_end_matches(['/', '\\'])
    .rsplit(['/', '\\'])
    .next()
    .unwrap_or(path)
}

/// Where a push lands: into a device folder under the host name, else at the
/// path itself. Pure.
pub fn push_target(remote: &str, remote_is_folder: bool, local: &Path) -> String {
  if remote_is_folder {
    super::files::guest_join(remote, leaf(&local.to_string_lossy()))
  } else {
    remote.to_string()
  }
}

/// Where a pull lands: into a host folder under the device name, else at the
/// path itself. Pure.
pub fn pull_target(local: &Path, local_is_folder: bool, remote: &str) -> PathBuf {
  if local_is_folder {
    local.join(leaf(remote))
  } else {
    local.to_path_buf()
  }
}

/// Which way a watched copy goes, and where it lands.
pub enum Direction {
  Push { target: String },
  Pull { target: PathBuf },
}

/// Emit progress until `done` is set.
pub fn watch(
  app: AppHandle,
  device_id: String,
  adb: Adb,
  serial: Serial,
  direction: Direction,
  total: Option<u64>,
  done: Arc<AtomicBool>,
) {
  tauri::async_runtime::spawn(async move {
    while !done.load(Ordering::SeqCst) {
      tokio::time::sleep(POLL).await;
      if done.load(Ordering::SeqCst) {
        break;
      }
      let bytes = match &direction {
        Direction::Pull { target } => transfer::host_size(target).unwrap_or(0),
        Direction::Push { target } => match transfer::remote_kind(&adb, &serial, target).await {
          Ok(RemoteKind::File { bytes }) => bytes,
          _ => 0,
        },
      };
      let progress = TransferProgress {
        device_id: device_id.clone(),
        bytes,
        total,
      };
      if let Err(e) = app.emit(EVENT_TRANSFER_PROGRESS, &progress) {
        log::warn!("could not emit {EVENT_TRANSFER_PROGRESS}: {e}");
      }
    }
  });
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_push_into_a_folder_lands_under_the_host_name() {
    assert_eq!(
      push_target("/sdcard/Download", true, Path::new("/tmp/app.log")),
      "/sdcard/Download/app.log"
    );
    assert_eq!(
      push_target("/sdcard/Download/x.log", false, Path::new("/tmp/app.log")),
      "/sdcard/Download/x.log"
    );
  }

  #[test]
  fn a_pull_into_a_folder_lands_under_the_device_name() {
    assert_eq!(
      pull_target(Path::new("/tmp/out"), true, "/sdcard/DCIM/photo.jpg"),
      PathBuf::from("/tmp/out/photo.jpg")
    );
    assert_eq!(
      pull_target(Path::new("/tmp/out.jpg"), false, "/sdcard/DCIM/photo.jpg"),
      PathBuf::from("/tmp/out.jpg")
    );
  }

  #[test]
  fn the_leaf_ignores_a_trailing_separator() {
    assert_eq!(leaf("/sdcard/Music/"), "Music");
    assert_eq!(leaf("C:\\Users\\me\\a.txt"), "a.txt");
  }
}
