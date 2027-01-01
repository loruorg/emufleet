//! What EmuFleet keeps on this computer.

use crate::old_emulators::{Leftovers, OldEmulators};
use crate::paths;
use std::path::{Path, PathBuf};

/// The data folder of EmuFleet.
#[tauri::command]
pub fn data_folder() -> PathBuf {
  paths::config_dir()
}

/// The path when it is a folder, `None` for a file or something that is gone.
/// A drop only says which paths it has.
#[tauri::command]
pub async fn dropped_folder(path: String) -> Option<String> {
  tokio::fs::metadata(Path::new(&path))
    .await
    .is_ok_and(|meta| meta.is_dir())
    .then_some(path)
}

async fn blocking<R: Send + 'static>(
  work: impl FnOnce(Leftovers) -> R + Send + 'static,
) -> Result<R, String> {
  tauri::async_runtime::spawn_blocking(|| work(Leftovers::of_this_computer()))
    .await
    .map_err(|error| error.to_string())
}

/// Emulators of an earlier version, when some are still on the disk.
#[tauri::command]
pub async fn old_emulators() -> Result<Option<OldEmulators>, String> {
  blocking(|leftovers| leftovers.find()).await
}

/// Delete them, for good. The interface asks first.
#[tauri::command]
pub async fn delete_old_emulators() -> Result<(), String> {
  blocking(|leftovers| leftovers.delete()).await?
}
