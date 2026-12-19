//! Macro commands: the library, recording, and playback.
//!
//! The work is in [`crate::macros`]. Every change is also sent as an event,
//! so a device window and the main window show the same state.

use crate::device::DeviceStore;
use crate::macros::device::{self as on_device, Where};
use crate::macros::model::{Macro, PlayOptions};
use crate::macros::record::{Recording, recorder};
use crate::macros::runs::{Run, runs};
use crate::macros::store::{self, Draft, library};
use serde::Serialize;
use tauri::{AppHandle, State};

/// The largest macro file an import reads.
const MAX_IMPORT_BYTES: u64 = 8 * 1024 * 1024;

/// Everything the macro UI shows, read one time when a window opens.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroState {
  pub macros: Vec<Macro>,
  pub recordings: Vec<Recording>,
  pub runs: Vec<Run>,
}

#[tauri::command]
pub async fn macro_state() -> Result<MacroState, String> {
  Ok(MacroState {
    macros: library().list(),
    recordings: recorder().list(),
    runs: runs().list(),
  })
}

#[tauri::command]
pub async fn list_macros() -> Result<Vec<Macro>, String> {
  Ok(library().list())
}

/// Create a macro, or replace one: a draft with an id replaces that macro.
#[tauri::command]
pub async fn save_macro(draft: Draft, app: AppHandle) -> Result<Macro, String> {
  let saved = library().save(draft, &chrono::Utc::now().to_rfc3339())?;
  on_device::emit_library(&app);
  Ok(saved)
}

#[tauri::command]
pub async fn delete_macro(id: String, app: AppHandle) -> Result<(), String> {
  library().delete(&id)?;
  on_device::emit_library(&app);
  Ok(())
}

/// Write a macro to a JSON file.
#[tauri::command]
pub async fn export_macro(id: String, path: String) -> Result<(), String> {
  let item = library()
    .get(&id)
    .ok_or_else(|| format!("There is no macro {id:?}."))?;
  let text = store::export(&item)?;
  tokio::fs::write(&path, text)
    .await
    .map_err(|e| format!("Could not write {path}: {e}"))
}

/// Add a macro from a JSON file. It gets a new id and no shortcut.
#[tauri::command]
pub async fn import_macro(path: String, app: AppHandle) -> Result<Macro, String> {
  let size = tokio::fs::metadata(&path)
    .await
    .map_err(|e| format!("Could not read {path}: {e}"))?
    .len();
  if size > MAX_IMPORT_BYTES {
    return Err("The file is larger than 8 MB.".to_string());
  }
  let text = tokio::fs::read_to_string(&path)
    .await
    .map_err(|e| format!("Could not read {path}: {e}"))?;
  let saved = library().save(store::import(&text)?, &chrono::Utc::now().to_rfc3339())?;
  on_device::emit_library(&app);
  Ok(saved)
}

/// Start recording the input a running device gets.
#[tauri::command]
pub async fn start_macro_recording(
  device_id: String,
  app: AppHandle,
  devices: State<'_, DeviceStore>,
) -> Result<Vec<Recording>, String> {
  let device = devices
    .get(&device_id)
    .ok_or_else(|| format!("There is no device {device_id:?}."))?;
  if !device.status.is_active() {
    return Err(format!("{} is not running.", device.display_name));
  }
  recorder().start(&device_id, chrono::Utc::now().to_rfc3339())?;
  Ok(on_device::emit_recordings(&app))
}

/// Stop recording and save the steps as a new macro called `name`.
#[tauri::command]
pub async fn stop_macro_recording(
  device_id: String,
  name: String,
  app: AppHandle,
) -> Result<Macro, String> {
  let steps = recorder().stop(&device_id);
  on_device::emit_recordings(&app);
  let steps = steps?;
  if steps.is_empty() {
    return Err("Nothing was recorded. Touch the screen or press a key while it records.".into());
  }
  let saved = library().save(
    Draft {
      id: None,
      name,
      steps,
      shortcut: None,
    },
    &chrono::Utc::now().to_rfc3339(),
  )?;
  on_device::emit_library(&app);
  Ok(saved)
}

/// Stop recording and keep nothing.
#[tauri::command]
pub async fn cancel_macro_recording(device_id: String, app: AppHandle) -> Result<(), String> {
  let stopped = recorder().stop(&device_id).map(drop);
  on_device::emit_recordings(&app);
  stopped
}

/// Play a macro on some devices, a sync group, or every running device.
#[tauri::command]
pub async fn play_macro(
  macro_id: String,
  target: Where,
  options: Option<PlayOptions>,
  app: AppHandle,
) -> Result<Run, String> {
  on_device::play(&app, &macro_id, &target, options.unwrap_or_default())
}

/// Stop playback: one run, what plays on some devices, or everything.
/// Gives how many devices were told to stop.
#[tauri::command]
pub async fn stop_macro(
  run_id: Option<String>,
  device_ids: Option<Vec<String>>,
) -> Result<usize, String> {
  Ok(runs().stop(run_id.as_deref(), &device_ids.unwrap_or_default()))
}
