//! Windows besides the main one: a device in its own window, and the fleet
//! wall in its own window.
//!
//! A window's label says what it shows, so a request for a window that is open
//! brings it to the front and does not open a second one. Only this module
//! makes or reads a label.
//!
//! Closing the main window is a quit, as before there were other windows: it
//! asks about live devices, and a quit closes every other window with it.
//! Closing any other window closes only that window and stops its streams.
//!
//! A device window has no title bar and no frame: the screen of the device,
//! and one strip of buttons beside it, on a transparent ground.

pub mod corners;
pub mod frame;
#[cfg(target_os = "linux")]
mod linux;
pub mod main_window;
pub mod place;
pub mod prefs;

use crate::catalog::find_preset;
use crate::device::{Device, DeviceStore};
use serde::Serialize;
use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard, OnceLock};
use tauri::{
  AppHandle, Emitter, Manager, Runtime, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

/// The label of the window the app opens with (`tauri.conf.json`).
pub const MAIN: &str = "main";
const FLEET: &str = "fleet";
const DEVICE_PREFIX: &str = "device-";

/// Sent to an open device window that is asked to start its device. The
/// payload is the device id.
const START_EVENT: &str = "device-window-start";

/// The screen a device without a known preset is sized for.
const FALLBACK_SCREEN: (u16, u16) = (1080, 2400);

/// What a device window shows, as its page asks for it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceWindowTarget {
  pub device_id: String,
  /// Start the device if it is stopped: the window was opened to launch it.
  /// True for one ask only.
  pub start: bool,
  /// The desktop shows through the window around the screen.
  pub floats: bool,
  /// The page drags the edges of the window, not the system.
  pub page_edges: bool,
  /// How round the corners were that the device drew last time, as a share
  /// of the short side of its screen.
  pub corner: Option<f64>,
}

/// Sent to the main window to show a device with all its controls.
const SHOW_EVENT: &str = "show-device";

/// The device that the main window shows, as its page gets it.
#[derive(Debug, Clone, Serialize)]
struct ShowDevice<'a> {
  id: &'a str,
  /// Open the editor of the game controls.
  edit: bool,
}

/// Device windows opened to start their device, until their page asks.
fn pending_starts() -> MutexGuard<'static, HashSet<String>> {
  static PENDING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
  PENDING
    .get_or_init(Mutex::default)
    .lock()
    .unwrap_or_else(|e| e.into_inner())
}

fn device_label(device_id: &str) -> String {
  format!("{DEVICE_PREFIX}{device_id}")
}

/// What the device window with this label shows.
pub fn device_target(label: &str) -> Result<DeviceWindowTarget, String> {
  let device_id = label
    .strip_prefix(DEVICE_PREFIX)
    .ok_or_else(|| format!("The window {label} does not show a device."))?;
  Ok(DeviceWindowTarget {
    device_id: device_id.to_string(),
    start: pending_starts().remove(label),
    floats: place::floats(label),
    page_edges: place::PAGE_EDGES,
    corner: prefs::corner(device_id),
  })
}

/// Width over height of a screen in pixels.
fn ratio_of((width, height): (u16, u16)) -> f64 {
  let (width, height) = if width == 0 || height == 0 {
    FALLBACK_SCREEN
  } else {
    (width, height)
  };
  f64::from(width) / f64::from(height)
}

/// The ground of the app, in its dark theme. WebView2 is white until its first
/// page, which takes seconds after a cold start.
#[cfg(windows)]
const GROUND: tauri::window::Color = tauri::window::Color(0, 0, 0, 255);

/// The look the fleet window shares with the main one: on macOS the window
/// buttons sit over the page's own top bar. On Windows it starts dark.
fn styled<'a, R: Runtime, M: Manager<R>>(
  builder: WebviewWindowBuilder<'a, R, M>,
) -> WebviewWindowBuilder<'a, R, M> {
  #[cfg(target_os = "macos")]
  let builder = builder
    .title_bar_style(tauri::TitleBarStyle::Overlay)
    .hidden_title(true)
    .traffic_light_position(tauri::LogicalPosition::new(16.0, 24.0));
  #[cfg(windows)]
  let builder = builder.background_color(GROUND);
  builder
}

fn focus<R: Runtime>(window: &WebviewWindow<R>) -> Result<(), String> {
  let _ = window.unminimize();
  window.show().map_err(|e| e.to_string())?;
  window.set_focus().map_err(|e| e.to_string())
}

/// Open a device in its own window, or bring its window to the front. With
/// `start`, the window starts the device if it is stopped, with the user's
/// start settings.
pub fn open_device(app: &AppHandle, device: &Device, start: bool) -> Result<(), String> {
  let label = device_label(&device.id);
  if let Some(window) = app.get_webview_window(&label) {
    if start {
      app
        .emit_to(label.as_str(), START_EVENT, &device.id)
        .map_err(|e| e.to_string())?;
    }
    return focus(&window);
  }
  if start {
    pending_starts().insert(label.clone());
  }
  let built = build_device(app, &label, device);
  if let Err(error) = built {
    // It can exist and be hidden still.
    if let Some(window) = app.get_webview_window(&label) {
      let _ = window.destroy();
    }
    pending_starts().remove(&label);
    place::forget(&label);
    return Err(format!(
      "The window for {} did not open: {error}",
      device.display_name
    ));
  }
  Ok(())
}

/// Build the window hidden, give it its place, then show it.
fn build_device(app: &AppHandle, label: &str, device: &Device) -> Result<(), String> {
  let screen = find_preset(&device.preset_id).map_or(FALLBACK_SCREEN, |p| (p.width, p.height));
  let kept = prefs::get(&device.id);
  #[cfg(target_os = "linux")]
  let floats = linux::desktop_floats(app);
  #[cfg(not(target_os = "linux"))]
  let floats = true;
  // No shadow: the system draws it around the window, not around the screen
  // and the strip.
  let builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App("device".into()));
  // Windows paints a frame into the surface of the window, for example after
  // it was in the task bar, and a see-through page shows it. So there is no
  // such surface.
  #[cfg(windows)]
  let builder = builder.no_redirection_bitmap(true);
  let window = builder
    .title(&device.display_name)
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .resizable(!place::PAGE_EDGES)
    .min_inner_size(frame::MIN_WINDOW.0, frame::MIN_WINDOW.1)
    .maximizable(false)
    .accept_first_mouse(true)
    .always_on_top(kept.pinned)
    .visible(false)
    .build()
    .map_err(|e| e.to_string())?;
  place::open(
    app,
    &window,
    ratio_of(screen),
    floats,
    prefs::place(&device.id),
  )?;
  #[cfg(target_os = "linux")]
  linux::follow(&window)?;
  window.show().map_err(|e| e.to_string())?;
  if kept.full_screen {
    prefs::apply(&window, kept)?;
  }
  window.set_focus().map_err(|e| e.to_string())
}

/// Show a device with all its controls in the main window. With `edit`, the
/// editor of its game controls opens there.
pub fn show_in_main(app: &AppHandle, device_id: &str, edit: bool) -> Result<(), String> {
  crate::lifecycle::quit::show_window(app);
  app
    .emit_to(
      MAIN,
      SHOW_EVENT,
      ShowDevice {
        id: device_id,
        edit,
      },
    )
    .map_err(|e| e.to_string())
}

/// Open the fleet wall in its own window, or bring it to the front.
pub fn open_fleet(app: &AppHandle) -> Result<(), String> {
  if let Some(window) = app.get_webview_window(FLEET) {
    return focus(&window);
  }
  styled(WebviewWindowBuilder::new(
    app,
    FLEET,
    WebviewUrl::App("fleet".into()),
  ))
  .title("Fleet")
  .inner_size(1120.0, 760.0)
  .min_inner_size(480.0, 400.0)
  .build()
  .map(|_| ())
  .map_err(|error| format!("The fleet window did not open: {error}"))
}

/// Close every window but the main one, for a quit.
pub fn close_others(app: &AppHandle) {
  for (label, window) in app.webview_windows() {
    if label != MAIN {
      place::keep(&window);
      let _ = window.destroy();
    }
  }
}

/// A window closed: its streams stop, and a start it never asked for is
/// dropped.
pub fn forget(label: &str) {
  crate::stream::frames::streams().stop_window(label);
  pending_starts().remove(label);
  place::forget(label);
}

/// A window the command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
  /// `--open <device id or name>`: start the device in its own window.
  Device(String),
  /// `--fleet`: the fleet window.
  Fleet,
}

/// The windows a command line asks for, in order. Other arguments are
/// skipped: the OS adds its own. Pure.
pub fn launches(args: &[String]) -> Vec<Launch> {
  let mut out = Vec::new();
  let mut rest = args.iter().skip(1);
  while let Some(arg) = rest.next() {
    if arg == "--fleet" {
      out.push(Launch::Fleet);
    } else if arg == "--open" {
      if let Some(key) = rest.next() {
        out.push(Launch::Device(key.clone()));
      }
    } else if let Some(key) = arg.strip_prefix("--open=") {
      out.push(Launch::Device(key.to_string()));
    }
  }
  out
}

/// Open the windows a command line asks for. False when it asks for none, so
/// a second launch with no arguments shows the main window.
pub fn open_from_args(app: &AppHandle, args: &[String]) -> bool {
  let asked = launches(args);
  for launch in &asked {
    let opened = match launch {
      Launch::Fleet => open_fleet(app),
      Launch::Device(key) => crate::api::app::find_device(&app.state::<DeviceStore>().list(), key)
        .map_err(|error| error.to_string())
        .and_then(|device| open_device(app, &device, true)),
    };
    if let Err(error) = opened {
      log::warn!("command line {launch:?}: {error}");
    }
  }
  !asked.is_empty()
}

#[cfg(test)]
mod tests {
  use super::*;

  fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(ToString::to_string).collect()
  }

  #[test]
  fn the_command_line_names_windows_and_skips_the_rest() {
    assert_eq!(launches(&args(&["emufleet"])), Vec::<Launch>::new());
    assert_eq!(
      launches(&args(&[
        "emufleet",
        "-psn_0_12345",
        "--open",
        "Pixel 9",
        "--fleet",
        "--open=abc",
      ])),
      vec![
        Launch::Device("Pixel 9".into()),
        Launch::Fleet,
        Launch::Device("abc".into()),
      ]
    );
    assert_eq!(
      launches(&args(&["emufleet", "--open"])),
      Vec::<Launch>::new(),
      "--open with no device names nothing"
    );
    assert_eq!(
      launches(&args(&["--fleet"])),
      Vec::<Launch>::new(),
      "the first argument is the program"
    );
  }

  #[test]
  fn a_screen_without_a_size_has_the_shape_of_a_phone() {
    assert_eq!(ratio_of((2560, 1600)), 1.6);
    assert_eq!(ratio_of((0, 1600)), ratio_of(FALLBACK_SCREEN));
  }

  #[test]
  fn only_a_device_label_has_a_device_and_a_start_is_given_once() {
    assert!(device_target(MAIN).is_err());
    assert!(device_target(FLEET).is_err());
    let label = device_label("dev-1");
    pending_starts().insert(label.clone());
    let target = device_target(&label).expect("target");
    assert_eq!((target.device_id.as_str(), target.start), ("dev-1", true));
    assert!(!device_target(&label).expect("target").start);
  }
}
