//! The folder of this computer that an emulator has. The work is in
//! [`crate::folder`].

use std::path::Path;

/// The path when it is a folder, `None` for a file or something that is gone.
/// A drop only says which paths it has.
#[tauri::command]
pub async fn dropped_folder(path: String) -> Option<String> {
  tokio::fs::metadata(Path::new(&path))
    .await
    .is_ok_and(|meta| meta.is_dir())
    .then_some(path)
}
