//! The main window on a screen that is lower than the window.
//!
//! The size in `tauri.conf.json` fits most screens. On a low screen, or at a
//! high scale, the window takes the height that is there, with its title bar
//! and above the task bar, so the tab bar is always in view.

#[cfg(windows)]
mod taskbar;

use tauri::{AppHandle, Context, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewWindow};

pub const MAIN: &str = "main";
/// The color before the page is there.
const GROUND: tauri::window::Color = tauri::window::Color(0, 0, 0, 255);

/// The smallest size where the display has room for it, in logical pixels.
/// The width is the same as in `tauri.conf.json`.
const MIN_WIDTH: f64 = 360.0;
const MIN_HEIGHT: f64 = 640.0;

/// A place on the desktop, in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Area {
  x: i32,
  y: i32,
  width: u32,
  height: u32,
}

/// What to change so that a window is inside the display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fit {
  /// The size of the content.
  inner: (u32, u32),
  /// The smallest height of the content.
  min_height: u32,
  /// The top left corner of the frame.
  position: (i32, i32),
}

/// Fit a window with this frame around this content into `room`. Pure.
fn fit(frame: Area, inner: (u32, u32), room: Area, scale: f64) -> Fit {
  let around = (
    frame.width.saturating_sub(inner.0),
    frame.height.saturating_sub(inner.1),
  );
  let height = room.height.saturating_sub(around.1).max(1);
  let inner = (inner.0, inner.1.min(height));
  // The left and top edges win when the window is larger than the display.
  let along = |at: i32, size: u32, start: i32, length: u32| {
    let last = i64::from(start) + i64::from(length) - i64::from(size);
    i64::from(at).min(last).max(i64::from(start)) as i32
  };
  Fit {
    inner,
    min_height: ((MIN_HEIGHT * scale).round() as u32).min(height),
    position: (
      along(frame.x, inner.0 + around.0, room.x, room.width),
      along(frame.y, inner.1 + around.1, room.y, room.height),
    ),
  }
}

fn keep<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<()> {
  if window.is_minimized()? || window.is_fullscreen()? || window.is_maximized()? {
    return Ok(());
  }
  let Some(monitor) = window.current_monitor()?.or(window.primary_monitor()?) else {
    return Ok(());
  };
  let (at, outer, inner) = (
    window.outer_position()?,
    window.outer_size()?,
    window.inner_size()?,
  );
  let area = monitor.work_area();
  let scale = monitor.scale_factor();
  let frame = Area {
    x: at.x,
    y: at.y,
    width: outer.width,
    height: outer.height,
  };
  let to = fit(
    frame,
    (inner.width, inner.height),
    Area {
      x: area.position.x,
      y: area.position.y,
      width: area.size.width,
      height: area.size.height,
    },
    scale,
  );
  window.set_min_size(Some(PhysicalSize::new(
    (MIN_WIDTH * scale).round() as u32,
    to.min_height,
  )))?;
  if to.inner != (inner.width, inner.height) {
    window.set_size(PhysicalSize::new(to.inner.0, to.inner.1))?;
  }
  if to.position != (at.x, at.y) {
    window.set_position(PhysicalPosition::new(to.position.0, to.position.1))?;
  }
  Ok(())
}

/// The app with a main window that is dark from its first moment on Windows.
/// It waits there for WebView2, which takes seconds after a cold start, and
/// is white without this.
pub fn starts_dark<R: Runtime>(mut context: Context<R>) -> Context<R> {
  if cfg!(windows) {
    for window in &mut context.config_mut().app.windows {
      window.background_color = Some(GROUND);
    }
  }
  context
}

/// Keep the whole main window on its display: at the start, and each time it
/// shows again, when the display can be another one.
pub fn keep_on_display<R: Runtime>(app: &AppHandle<R>) {
  let Some(window) = app.get_webview_window(MAIN) else {
    return;
  };
  if let Err(error) = keep(&window) {
    log::warn!("the main window was not fitted to its display: {error}");
  }
}

/// Give the main window the icon that the task bar of Windows shows.
#[cfg(windows)]
pub fn show_icon<R: Runtime>(app: &AppHandle<R>) {
  let Some(window) = app.get_webview_window(MAIN) else {
    return;
  };
  if let Err(error) = taskbar::show_icon(&window) {
    log::warn!("the task bar does not show the icon of the main window: {error}");
  }
}

/// Bring the window back, for the dock and a second start.
pub fn show(app: &AppHandle) {
  if let Some(window) = app.get_webview_window(MAIN) {
    let _ = window.show();
    let _ = window.unminimize();
    keep_on_display(app);
    let _ = window.set_focus();
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// The frame that Windows puts around a window, at this scale.
  fn framed(x: i32, y: i32, inner: (u32, u32), scale: f64) -> Area {
    let side = (16.0 * scale) as u32;
    let caption = (39.0 * scale) as u32;
    Area {
      x,
      y,
      width: inner.0 + side,
      height: inner.1 + caption,
    }
  }

  fn room(width: u32, height: u32) -> Area {
    Area {
      x: 0,
      y: 0,
      width,
      height,
    }
  }

  fn whole(fit: Fit, frame: Area, inner: (u32, u32), room: Area) -> bool {
    let height = fit.inner.1 + frame.height - inner.1;
    fit.position.1 >= room.y
      && i64::from(fit.position.1) + i64::from(height) <= i64::from(room.y) + i64::from(room.height)
  }

  #[test]
  fn a_window_with_room_stays_as_it_is() {
    let inner = (430, 880);
    let frame = framed(700, 80, inner, 1.0);
    let to = fit(frame, inner, room(1920, 1032), 1.0);
    assert_eq!((to.inner, to.position), (inner, (700, 80)));
    assert_eq!(to.min_height, 640);
  }

  #[test]
  fn a_low_screen_takes_its_height() {
    for (area, scale) in [
      (room(1024, 720), 1.0),
      (room(1366, 720), 1.25),
      (room(1366, 696), 1.5),
      (room(1920, 1008), 1.5),
    ] {
      let inner = ((430.0 * scale) as u32, (880.0 * scale) as u32);
      let frame = framed(300, -30, inner, scale);
      let to = fit(frame, inner, area, scale);
      assert!(whole(to, frame, inner, area), "{area:?} at {scale}: {to:?}");
      assert_eq!(to.inner.0, inner.0, "the width stays");
      assert!(to.min_height <= to.inner.1, "{to:?}");
    }
  }

  #[test]
  fn a_window_over_the_edge_comes_back() {
    let inner = (430, 600);
    let frame = framed(1800, 700, inner, 1.0);
    let to = fit(frame, inner, room(1920, 1032), 1.0);
    assert_eq!(to.inner, inner);
    assert_eq!(to.position, (1920 - 446, 1032 - 639));
  }
}
