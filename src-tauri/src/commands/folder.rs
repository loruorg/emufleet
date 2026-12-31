//! The folder of this computer that an emulator has. The work is in
//! [`crate::folder`].

use crate::folder::{self, Answer, DeviceFolder};
use std::path::Path;
use tauri::AppHandle;

/// The path when it is a folder, `None` for a file or something that is gone.
/// A drop only says which paths it has.
#[tauri::command]
pub async fn dropped_folder(path: String) -> Option<String> {
  tokio::fs::metadata(Path::new(&path))
    .await
    .is_ok_and(|meta| meta.is_dir())
    .then_some(path)
}

/// The folder of an emulator, and what there is to tell about it.
#[tauri::command]
pub async fn device_folder(app: AppHandle, id: String) -> DeviceFolder {
  folder::get(&app, &id)
}

/// Give an emulator a folder, or take it away with `null`.
#[tauri::command]
pub async fn set_device_folder(
  app: AppHandle,
  id: String,
  path: Option<String>,
) -> Result<DeviceFolder, String> {
  folder::set(&app, &id, path).await
}

/// Yes to what the folder asked: copy a large folder, copy the files back, or
/// hide a message that was read. With `delete`, a folder that is empty on
/// purpose deletes its files in Android too.
#[tauri::command]
pub async fn confirm_device_folder(
  app: AppHandle,
  id: String,
  delete: Option<bool>,
) -> Result<DeviceFolder, String> {
  let answer = if delete.unwrap_or(false) {
    Answer::Delete
  } else {
    Answer::Yes
  };
  folder::confirm(&app, &id, answer)
}
