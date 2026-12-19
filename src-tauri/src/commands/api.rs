//! Local API and MCP server commands. The server itself is [`crate::api`].
//!
//! Every command is `async`, so none runs on the IPC thread: start and stop
//! bind and close a socket, and the token commands write a file.
//!
//! Turning the server on, a new port and a new token each rewrite the AI
//! clients that have EmuFleet ([`integrations::refresh`]).

use crate::api::{self, ApiState, ApiStatus, traffic::RequestRow};
use crate::integrations::{self, Reason};
use tauri::{AppHandle, Manager};

/// Whether the server is enabled and running, where, and how busy.
#[tauri::command]
pub async fn api_status(app: AppHandle) -> Result<ApiStatus, String> {
  Ok(api::status(&app))
}

/// Turn the server on or off. Persisted. A port that cannot be bound is
/// reported in the returned status's `error`, not as a command failure.
#[tauri::command]
pub async fn api_set_enabled(app: AppHandle, enabled: bool) -> Result<ApiStatus, String> {
  let status = api::set_enabled(&app, enabled).await;
  if enabled {
    integrations::refresh(&app, Reason::Enabled).await;
  }
  Ok(status)
}

/// Change the port (1024 to 65535). A running server moves to it at once.
#[tauri::command]
pub async fn api_set_port(app: AppHandle, port: u16) -> Result<ApiStatus, String> {
  let status = api::set_port(&app, port).await?;
  integrations::refresh(&app, Reason::Port).await;
  Ok(status)
}

/// Whether a tool call through the stdio bridge starts the app, and whether
/// every AI client uses the bridge. A change of the second rewrites the
/// clients that have EmuFleet.
#[tauri::command]
pub async fn api_set_bridge_options(
  app: AppHandle,
  launch_from_bridge: Option<bool>,
  clients_use_bridge: Option<bool>,
) -> Result<ApiStatus, String> {
  let status = api::set_bridge_options(&app, launch_from_bridge, clients_use_bridge);
  if clients_use_bridge.is_some() {
    integrations::refresh(&app, Reason::Bridge).await;
  }
  Ok(status)
}

/// The bearer token, created on first use.
#[tauri::command]
pub async fn api_reveal_token(app: AppHandle) -> Result<String, String> {
  api::reveal_token(&app)
}

/// A new bearer token. Clients holding the old one are refused from now on.
#[tauri::command]
pub async fn api_rotate_token(app: AppHandle) -> Result<String, String> {
  let token = api::rotate_token(&app)?;
  integrations::refresh(&app, Reason::Token).await;
  Ok(token)
}

/// The last 50 requests, oldest first. Method, path, tool, status and time
/// only; never a body, a token or a shell command.
#[tauri::command]
pub async fn api_recent_requests(app: AppHandle) -> Result<Vec<RequestRow>, String> {
  Ok(app.state::<ApiState>().recent())
}
