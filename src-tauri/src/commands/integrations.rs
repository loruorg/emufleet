//! AI client install commands and the API examples' helpers. The work is in
//! [`crate::integrations`].
//!
//! Every command is `async`: each one reads or writes files in the home
//! folder, and an add can start the local API.

use crate::api;
use crate::integrations::{
  self, Action, ClientStatus, Installed, InstalledAll, Preview, RemovedAll, examples,
};

/// Every supported AI client, with what its config file says about EmuFleet.
#[tauri::command]
pub async fn integrations_list(app: tauri::AppHandle) -> Result<Vec<ClientStatus>, String> {
  integrations::list(&app).await
}

/// Add EmuFleet to one client. Turns the local API on when it is off.
#[tauri::command]
pub async fn integrations_add(app: tauri::AppHandle, id: String) -> Result<Installed, String> {
  integrations::add(&app, id).await
}

/// Add EmuFleet to every installed client that does not have a current entry.
#[tauri::command]
pub async fn integrations_add_all(app: tauri::AppHandle) -> Result<InstalledAll, String> {
  integrations::add_all(&app).await
}

/// Rewrite one client's entry with the current port, token and bridge.
#[tauri::command]
pub async fn integrations_update(app: tauri::AppHandle, id: String) -> Result<Installed, String> {
  integrations::update(&app, id).await
}

/// Remove every EmuFleet entry from one client.
#[tauri::command]
pub async fn integrations_remove(
  app: tauri::AppHandle,
  id: String,
) -> Result<ClientStatus, String> {
  integrations::remove(&app, id).await
}

/// Remove every EmuFleet entry from every client that has one.
#[tauri::command]
pub async fn integrations_remove_all(app: tauri::AppHandle) -> Result<RemovedAll, String> {
  integrations::remove_all(&app).await
}

/// The lines an add, update or remove would change in each client's file,
/// with the token hidden. Writes nothing. `id` names the client for a single
/// add, update or remove.
#[tauri::command]
pub async fn integrations_preview(
  app: tauri::AppHandle,
  action: Action,
  id: Option<String>,
) -> Result<Vec<Preview>, String> {
  integrations::preview(&app, action, id).await
}

/// Send one GET request under `/v1/` to the running local API with the token.
#[tauri::command]
pub async fn integrations_try(
  app: tauri::AppHandle,
  path: String,
) -> Result<examples::Tried, String> {
  examples::check_path(&path)?;
  let status = api::status(&app);
  if !status.running {
    return Err("The local API is off. Turn it on to try a request.".to_string());
  }
  let token = api::reveal_token(&app)?;
  examples::try_get(status.port, &token, &path).await
}

/// Save the OpenAPI document in the Downloads folder. Returns the file path.
#[tauri::command]
pub async fn integrations_save_openapi(app: tauri::AppHandle) -> Result<String, String> {
  let port = api::status(&app).port;
  tauri::async_runtime::spawn_blocking(move || {
    let dir = examples::downloads_dir()?;
    examples::save_openapi_in(&dir, port).map(|path| path.display().to_string())
  })
  .await
  .map_err(|e| e.to_string())?
}
