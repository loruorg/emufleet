//! In-app updates: check, download, restart. See [`crate::updater`].

use crate::updater::{self, DownloadProgress, UpdateInfo, UpdaterState};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};

/// Ask the release feed for a newer version. `automatic` marks the check at
/// launch, which a development build skips so it never reaches the network.
#[tauri::command]
pub async fn updater_check(
  automatic: bool,
  app: AppHandle,
  state: State<'_, UpdaterState>,
) -> Result<Option<UpdateInfo>, String> {
  if automatic && cfg!(debug_assertions) {
    return Ok(None);
  }
  updater::check(&app, &state).await
}

/// Download and verify the update the last check found.
#[tauri::command]
pub async fn updater_download(
  on_progress: Channel<DownloadProgress>,
  state: State<'_, UpdaterState>,
) -> Result<(), String> {
  updater::download(&state, &on_progress).await
}

/// Install the downloaded update and restart. `false` when the user cancels.
#[tauri::command]
pub async fn updater_restart(
  app: AppHandle,
  state: State<'_, UpdaterState>,
) -> Result<bool, String> {
  updater::restart(&app, &state).await
}

/// Open a version's release page, or the list of releases.
#[tauri::command]
pub fn updater_open_release(version: Option<String>, app: AppHandle) -> Result<(), String> {
  updater::open_release(&app, version.as_deref())
}
