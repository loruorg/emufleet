//! Android apps that run as programs of this computer. The work is in
//! [`crate::compat`]; `src/types/compat.ts` is the contract.

use crate::compat::engine;
use crate::compat::model::{Added, App, Failure, Licence, Options, Plan, Status};
use std::path::PathBuf;

#[tauri::command]
pub async fn compat_status() -> Status {
  engine().status().await
}

#[tauri::command]
pub async fn compat_licence() -> Result<Licence, Failure> {
  engine().licence().await
}

/// Get what is missing. It answers at once, and `compat-setup` tells the rest.
#[tauri::command]
pub async fn compat_setup(accept_licence: bool, abi: Option<String>) -> Result<(), Failure> {
  engine().start_setup(accept_licence, abi)
}

#[tauri::command]
pub async fn compat_cancel_setup() {
  engine().cancel_setup();
}

#[tauri::command]
pub async fn compat_apps() -> Result<Vec<App>, Failure> {
  engine().apps().await
}

/// Sort the files of one drop into apps.
#[tauri::command]
pub async fn compat_plan(paths: Vec<String>) -> Result<Plan, Failure> {
  engine().plan(paths).await
}

/// Add one app from its files to the phone that the person sees, or to another
/// one when that one does not run it. With `set_up`, everything it needs
/// follows without another command.
#[tauri::command]
pub async fn compat_add(
  paths: Vec<PathBuf>,
  set_up: bool,
  phone_id: Option<String>,
) -> Result<Added, Failure> {
  engine().add_near(paths, set_up, phone_id).await
}

#[tauri::command]
pub async fn compat_open(id: String) -> Result<(), Failure> {
  engine().open(&id).await
}

#[tauri::command]
pub async fn compat_close(id: String) -> Result<(), Failure> {
  engine().close(&id).await
}

#[tauri::command]
pub async fn compat_remove(id: String) -> Result<(), Failure> {
  engine().remove(&id).await
}

#[tauri::command]
pub async fn compat_duplicate(id: String, phone_id: Option<String>) -> Result<App, Failure> {
  engine().duplicate(&id, phone_id.as_deref()).await
}

#[tauri::command]
pub async fn compat_rename(id: String, name: String) -> Result<App, Failure> {
  engine().rename(&id, &name).await
}

#[tauri::command]
pub async fn compat_set_options(id: String, options: Options) -> Result<App, Failure> {
  engine().set_options(&id, options).await
}

/// Save a picture of a running app. Answers its path.
#[tauri::command]
pub async fn compat_screenshot(id: String) -> Result<PathBuf, Failure> {
  engine().screenshot(&id).await
}
