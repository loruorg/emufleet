//! A device, or the fleet wall, in its own window.

use crate::device::DeviceStore;
use crate::windows::{self, DeviceWindowTarget};
use tauri::{AppHandle, State, Webview};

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
