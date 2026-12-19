//! Pause and resume a running device. The work is in [`crate::vmstate`].

use tauri::AppHandle;

/// Freeze a running device: the VM stops and keeps its state.
#[tauri::command]
pub async fn pause_device(id: String, app: AppHandle) -> Result<(), String> {
  crate::vmstate::pause(&app, &id).await
}

/// Continue a paused device where it stopped.
#[tauri::command]
pub async fn resume_device(id: String, app: AppHandle) -> Result<(), String> {
  crate::vmstate::resume(&app, &id).await
}

/// The ids of the paused devices.
#[tauri::command]
pub async fn paused_devices(app: AppHandle) -> Result<Vec<String>, String> {
  Ok(crate::vmstate::paused_ids(&app).await)
}
