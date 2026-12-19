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

/// A new device window fits a screen this tall, in logical pixels.
const SCREEN_HEIGHT: f64 = 720.0;
/// And no wider than this, for a landscape screen.
const SCREEN_WIDTH_MAX: f64 = 960.0;
/// Room around the screen: the bar on top, the keys and the caption under
/// it, and the frame. The same as `CHROME_*` in the device window's page.
const CHROME_HEIGHT: f64 = 164.0;
const CHROME_WIDTH: f64 = 48.0;
/// The screen a device without a known preset is sized for.
const FALLBACK_SCREEN: (u16, u16) = (1080, 2400);

/// What a device window shows, as its page asks for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceWindowTarget {
  pub device_id: String,
  /// Start the device if it is stopped: the window was opened to launch it.
  /// True for one ask only.
  pub start: bool,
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
  })
}

/// The inner size of a new device window for a screen of `width` by `height`
/// pixels, in logical pixels. Pure.
fn device_window_size((width, height): (u16, u16)) -> (f64, f64) {
  let (width, height) = if width == 0 || height == 0 {
    FALLBACK_SCREEN
  } else {
    (width, height)
  };
  let ratio = f64::from(width) / f64::from(height);
  let screen_height = SCREEN_HEIGHT.min(SCREEN_WIDTH_MAX / ratio);
  (
    (screen_height * ratio + CHROME_WIDTH).round(),
    (screen_height + CHROME_HEIGHT).round(),
  )
}

/// The look every extra window shares with the main one: on macOS the
/// window buttons sit over the page's own top bar.
fn styled<'a, R: Runtime, M: Manager<R>>(
  builder: WebviewWindowBuilder<'a, R, M>,
) -> WebviewWindowBuilder<'a, R, M> {
  #[cfg(target_os = "macos")]
  let builder = builder
    .title_bar_style(tauri::TitleBarStyle::Overlay)
    .hidden_title(true)
    .traffic_light_position(tauri::LogicalPosition::new(16.0, 24.0));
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
  let screen = find_preset(&device.preset_id).map_or(FALLBACK_SCREEN, |p| (p.width, p.height));
  let (width, height) = device_window_size(screen);
  let kept = prefs::get(&device.id);
  let built = styled(WebviewWindowBuilder::new(
    app,
    &label,
    WebviewUrl::App("device".into()),
  ))
  .title(&device.display_name)
  .inner_size(width, height)
  .min_inner_size(320.0, 480.0)
  .always_on_top(kept.pinned)
  .fullscreen(kept.full_screen)
  .build();
  if let Err(error) = built {
    pending_starts().remove(&label);
    return Err(format!(
      "The window for {} did not open: {error}",
      device.display_name
    ));
  }
  Ok(())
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
      let _ = window.destroy();
    }
  }
}

/// A window closed: its streams stop, and a start it never asked for is
/// dropped.
pub fn forget(label: &str) {
  crate::stream::frames::streams().stop_window(label);
  pending_starts().remove(label);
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
  fn a_device_window_fits_its_screen() {
    let (width, height) = device_window_size((1080, 2400));
    assert_eq!(height, SCREEN_HEIGHT + CHROME_HEIGHT);
    assert_eq!(width, (SCREEN_HEIGHT * 0.45 + CHROME_WIDTH).round());

    let (width, height) = device_window_size((2560, 1600));
    assert_eq!(
      width,
      SCREEN_WIDTH_MAX + CHROME_WIDTH,
      "landscape is capped by width"
    );
    assert_eq!(height, (SCREEN_WIDTH_MAX / 1.6 + CHROME_HEIGHT).round());

    assert_eq!(
      device_window_size((0, 0)),
      device_window_size(FALLBACK_SCREEN)
    );
  }

  #[test]
  fn only_a_device_label_has_a_device_and_a_start_is_given_once() {
    assert!(device_target(MAIN).is_err());
    assert!(device_target(FLEET).is_err());
    let label = device_label("dev-1");
    pending_starts().insert(label.clone());
    assert_eq!(
      device_target(&label),
      Ok(DeviceWindowTarget {
        device_id: "dev-1".into(),
        start: true
      })
    );
    assert!(!device_target(&label).expect("target").start);
  }
}
