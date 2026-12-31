//! Device windows on Linux: whether the desktop shows through them, and the
//! shape that the window manager keeps while it resizes them.

use super::frame::{Rect, Shape};
use super::{DEVICE_PREFIX, place};
use gtk::gdk::{self, EventType, Geometry, Gravity, WindowHints};
use gtk::glib::Propagation;
use gtk::prelude::*;
use std::sync::{Once, mpsc};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, Runtime, WebviewWindow};

/// Sent to a device window when a compositor starts or stops. The payload is
/// whether the desktop shows through the window.
const FLOATS_EVENT: &str = "device-window-floats";

/// How long to wait for the main thread, the only one that may read GTK.
const MAIN_THREAD_WAIT: Duration = Duration::from_secs(2);

fn screen_floats(screen: &gdk::Screen) -> bool {
  screen.is_composited() && screen.rgba_visual().is_some()
}

/// Whether this desktop shows through a transparent window. It does not when
/// no compositor runs.
pub fn desktop_floats<R: Runtime>(app: &AppHandle<R>) -> bool {
  let (answer, asked) = mpsc::channel();
  let sent = app.run_on_main_thread(move || {
    let _ = answer.send(gdk::Screen::default().is_some_and(|screen| screen_floats(&screen)));
  });
  sent.is_ok() && asked.recv_timeout(MAIN_THREAD_WAIT).unwrap_or(false)
}

/// The shape as window manager hints. X11 takes the room around the screen
/// off the size before it looks at the aspect, so the hints say exactly what
/// the window is. GDK on Wayland has no such rule, and the page settles the
/// size after the drag there.
fn hint(window: &gdk::Window, shape: &Shape) {
  if !window.display().backend().is_x11() {
    return;
  }
  let scale = f64::from(window.scale_factor());
  let whole = |value: f64| (value / scale).round() as i32;
  let (least_width, least_height) = shape.min_window();
  window.set_geometry_hints(
    &Geometry::new(
      whole(least_width),
      whole(least_height),
      0,
      0,
      whole(shape.around.0),
      whole(shape.around.1),
      1,
      1,
      shape.ratio,
      shape.ratio,
      Gravity::NorthWest,
    ),
    WindowHints::MIN_SIZE | WindowHints::BASE_SIZE | WindowHints::ASPECT,
  );
}

/// Move and resize in one request, so the window manager sees no wrong shape
/// between the two.
pub fn put<R: Runtime>(window: &WebviewWindow<R>, to: Rect) -> Result<(), String> {
  let target = window.clone();
  window
    .run_on_main_thread(move || {
      let Ok(gtk_window) = target.gtk_window() else {
        return;
      };
      let Some(surface) = gtk_window.window() else {
        return;
      };
      let scale = f64::from(surface.scale_factor());
      let whole = |value: f64| (value / scale).round() as i32;
      if surface.display().backend().is_x11() {
        if let Some(shape) = place::shape_of(target.label(), scale) {
          hint(&surface, &shape);
        }
        surface.move_resize(whole(to.x), whole(to.y), whole(to.width), whole(to.height));
      } else {
        gtk_window.resize(whole(to.width), whole(to.height));
      }
    })
    .map_err(|e| e.to_string())
}

/// Follow the compositor: tell each device window when the desktop starts or
/// stops to show through it. One handler for the life of the app.
fn follow_compositor<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
  static FOLLOWED: Once = Once::new();
  let mut first = false;
  FOLLOWED.call_once(|| first = true);
  if !first {
    return Ok(());
  }
  let handle = app.clone();
  app
    .run_on_main_thread(move || {
      let Some(screen) = gdk::Screen::default() else {
        return;
      };
      screen.connect_composited_changed(move |screen| {
        let floats = screen_floats(screen);
        for (label, window) in handle.webview_windows() {
          if !label.starts_with(DEVICE_PREFIX) {
            continue;
          }
          let _ = window.emit_to(label.as_str(), FLOATS_EVENT, floats);
          if let Err(error) = place::set_floats(&window, floats) {
            log::warn!("{label} did not follow the compositor: {error}");
          }
        }
      });
    })
    .map_err(|e| e.to_string())
}

/// Follow the compositor, and give the window manager the shape before each
/// drag. GTK writes its own hints when it resizes a window, so the shape is
/// set again at each press.
pub fn follow<R: Runtime>(window: &WebviewWindow<R>) -> Result<(), String> {
  follow_compositor(window.app_handle())?;
  let label = window.label().to_string();
  window
    .with_webview(move |webview| {
      webview.inner().connect_event(move |webview, event| {
        if event.event_type() == EventType::ButtonPress
          && let Some(surface) = webview.toplevel().and_then(|top| top.window())
          && let Some(shape) = place::shape_of(&label, f64::from(surface.scale_factor()))
        {
          hint(&surface, &shape);
        }
        Propagation::Proceed
      });
    })
    .map_err(|e| e.to_string())
}
