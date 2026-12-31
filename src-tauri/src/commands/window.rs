//! A device, or the fleet wall, in its own window.

use crate::device::DeviceStore;
use crate::windows::{self, DeviceWindowTarget, frame::Edge};
use tauri::{AppHandle, Manager, State, Webview, WebviewWindow};

/// Open a device in its own window, or bring that window to the front. With
/// `start`, the window starts the device if it is stopped.
///
/// `async` because a window built inside a synchronous command deadlocks on
/// Windows.
#[tauri::command]
pub async fn open_device_window(
  id: String,
  start: bool,
  app: AppHandle,
  devices: State<'_, DeviceStore>,
) -> Result<(), String> {
  let device = devices.get(&id).ok_or("Device not found")?;
  windows::open_device(&app, &device, start)
}

/// Open the fleet wall in its own window, or bring it to the front.
#[tauri::command]
pub async fn open_fleet_window(app: AppHandle) -> Result<(), String> {
  windows::open_fleet(&app)
}

/// What the calling device window shows.
#[tauri::command]
pub fn device_window_target(webview: Webview) -> Result<DeviceWindowTarget, String> {
  windows::device_target(webview.label())
}

fn window_of(webview: &Webview) -> Result<WebviewWindow, String> {
  webview
    .app_handle()
    .get_webview_window(webview.label())
    .ok_or_else(|| "This window is closed.".to_string())
}

/// Give the calling device window the shape of its screen. `ratio` is the
/// width of the screen over its height.
#[tauri::command]
pub async fn fit_device_window(ratio: f64, webview: Webview) -> Result<(), String> {
  windows::place::fit(&window_of(&webview)?, ratio)
}

/// Drag an edge of the calling device window by (`dx`, `dy`) logical pixels
/// from where the drag started. `first` starts a drag.
#[tauri::command]
pub async fn drag_device_window_edge(
  edge: Edge,
  dx: f64,
  dy: f64,
  first: bool,
  webview: Webview,
) -> Result<(), String> {
  windows::place::drag(&window_of(&webview)?, edge, (dx, dy), first)
}

/// Show a device with all its controls in the main window. With `edit`, the
/// editor of its game controls opens there.
#[tauri::command]
pub async fn show_device_controls(id: String, edit: bool, app: AppHandle) -> Result<(), String> {
  windows::show_in_main(&app, &id, edit)
}
