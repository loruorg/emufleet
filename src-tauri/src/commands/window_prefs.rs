//! Pin on top and full screen for a device window, kept per device.
//!
//! `async`, so the window calls do not run on the thread that dispatches IPC.

use crate::windows::{self, prefs::WindowPrefs};
use tauri::{Manager, Webview};

fn device_of(webview: &Webview) -> Result<String, String> {
  Ok(windows::prefs::device_of_label(webview.label())?.to_string())
}

/// What the calling device window keeps, as it is now.
#[tauri::command]
pub async fn device_window_prefs(webview: Webview) -> Result<WindowPrefs, String> {
  let id = device_of(&webview)?;
  let kept = windows::prefs::get(&id);
  Ok(
    webview
      .app_handle()
      .get_webview_window(webview.label())
      .map_or(kept, |window| windows::prefs::read(&window, kept)),
  )
}

/// Pin the calling device window on top, or put it in full screen, and keep
/// the choice for the device.
#[tauri::command]
pub async fn set_device_window_prefs(
  prefs: WindowPrefs,
  webview: Webview,
) -> Result<WindowPrefs, String> {
  let id = device_of(&webview)?;
  let window = webview
    .app_handle()
    .get_webview_window(webview.label())
    .ok_or("This window is closed.")?;
  windows::prefs::apply(&window, prefs)?;
  windows::prefs::put(&id, prefs)?;
  Ok(prefs)
}

/// Keep what the window shows now, for a window that the OS took out of full
/// screen or off the top.
#[tauri::command]
pub async fn sync_device_window_prefs(webview: Webview) -> Result<WindowPrefs, String> {
  let id = device_of(&webview)?;
  let kept = windows::prefs::get(&id);
  let Some(window) = webview.app_handle().get_webview_window(webview.label()) else {
    return Ok(kept);
  };
  let now = windows::prefs::read(&window, kept);
  if now != kept {
    windows::prefs::put(&id, now)?;
    // Out of full screen, the window lost its level.
    if !now.full_screen {
      window
        .set_always_on_top(now.pinned)
        .map_err(|e| e.to_string())?;
    }
  }
  Ok(now)
}
