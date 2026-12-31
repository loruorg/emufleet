//! Device windows on Linux: whether the desktop shows through them, and the
//! drags of their edges.
//!
//! On X11 the app drags the edges, so the window has its shape at each step.
//! The aspect hints of X11 cannot do it: many window managers do not take the
//! fixed room around the screen off the size before they look at the aspect.
//! On Wayland only the compositor can resize from an edge, and the page
//! settles the size after the drag.

use super::frame::{Edge, Rect};
use super::{DEVICE_PREFIX, place};
use gtk::gdk::{self, EventType};
use gtk::glib::Propagation;
use gtk::prelude::*;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Once, mpsc};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, Runtime, WebviewWindow};

/// Sent to a device window when a compositor starts or stops. The payload is
/// whether the desktop shows through the window.
const FLOATS_EVENT: &str = "device-window-floats";

/// Sent to a device window in full screen when the mouse reaches its right
/// edge. The runtime keeps the moves in the outer 5 pixels of a window without
/// a frame for itself, so the page does not see them.
const RIGHT_EDGE_EVENT: &str = "device-window-right-edge";
const RIGHT_EDGE: f64 = 16.0;

/// How long to wait for the main thread, the only one that may read GTK.
const MAIN_THREAD_WAIT: Duration = Duration::from_secs(2);

/// Set when a device window opens, from the main thread.
static WAYLAND: AtomicBool = AtomicBool::new(false);

/// On Wayland an app cannot learn or set the place of its windows.
pub fn on_wayland() -> bool {
  WAYLAND.load(Ordering::Relaxed)
}

fn screen_floats(screen: &gdk::Screen) -> bool {
  screen.is_composited() && screen.rgba_visual().is_some()
}

/// Whether this desktop shows through a transparent window. It does not when
/// no compositor runs.
pub fn desktop_floats<R: Runtime>(app: &AppHandle<R>) -> bool {
  let (answer, asked) = mpsc::channel();
  let sent = app.run_on_main_thread(move || {
    let wayland = gdk::Display::default().is_some_and(|display| display.backend().is_wayland());
    WAYLAND.store(wayland, Ordering::Relaxed);
    let _ = answer.send(gdk::Screen::default().is_some_and(|screen| screen_floats(&screen)));
  });
  sent.is_ok() && asked.recv_timeout(MAIN_THREAD_WAIT).unwrap_or(false)
}

/// Move and resize in one request, so no wrong shape shows between the two.
/// `to` is in physical pixels.
fn place_surface(surface: &gdk::Window, to: Rect) {
  let scale = f64::from(surface.scale_factor());
  let whole = |value: f64| (value / scale).round() as i32;
  surface.move_resize(whole(to.x), whole(to.y), whole(to.width), whole(to.height));
}

/// Give the window this size and place.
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
      if is_x11(&surface) {
        place_surface(&surface, to);
      } else {
        // Wayland gives an app no place, only a size.
        let scale = f64::from(surface.scale_factor());
        gtk_window.resize(
          (to.width / scale).round() as i32,
          (to.height / scale).round() as i32,
        );
      }
    })
    .map_err(|e| e.to_string())
}

fn is_x11(surface: &gdk::Window) -> bool {
  surface.display().backend().is_x11()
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

/// Follow the compositor, and on X11 drag the edges of the window.
pub fn follow<R: Runtime>(window: &WebviewWindow<R>) -> Result<(), String> {
  follow_compositor(window.app_handle())?;
  let target = window.clone();
  window
    .with_webview(move |webview| {
      let held = Cell::new(None::<(f64, f64, Edge)>);
      let at_right = Cell::new(false);
      // `event` comes before the signals of each kind of event, so an edge
      // that is dragged here starts no drag of the runtime.
      webview.inner().connect_event(move |webview, event| {
        let Some(surface) = webview.toplevel().and_then(|top| top.window()) else {
          return Propagation::Proceed;
        };
        if event.event_type() == EventType::MotionNotify && held.get().is_none() {
          let right = event
            .coords()
            .is_some_and(|(x, _)| x >= f64::from(surface.width()) - RIGHT_EDGE);
          if right && !at_right.replace(right) && target.is_fullscreen().unwrap_or(false) {
            let _ = target.emit_to(target.label(), RIGHT_EDGE_EVENT, ());
          }
          at_right.set(right);
        }
        if !is_x11(&surface) {
          return Propagation::Proceed;
        }
        let at = event.root_coords().unwrap_or_default();
        match event.event_type() {
          EventType::ButtonPress if event.button() == Some(1) => {
            let origin = surface.root_origin();
            let inside = (at.0 - f64::from(origin.0), at.1 - f64::from(origin.1));
            let size = (f64::from(surface.width()), f64::from(surface.height()));
            let Some(edge) = Edge::at(inside, size).filter(|_| !place::system_sized(&target))
            else {
              return Propagation::Proceed;
            };
            held.set(Some((at.0, at.1, edge)));
            drag(&target, edge, (0.0, 0.0), true);
          }
          EventType::MotionNotify if held.get().is_some() => {
            if let Some((x, y, edge)) = held.get() {
              drag(&target, edge, (at.0 - x, at.1 - y), false);
            }
          }
          EventType::ButtonRelease if held.take().is_some() => {}
          _ => return Propagation::Proceed,
        }
        Propagation::Stop
      });
    })
    .map_err(|e| e.to_string())
}

fn drag<R: Runtime>(window: &WebviewWindow<R>, edge: Edge, by: (f64, f64), first: bool) {
  if let Err(error) = place::drag(window, edge, by, first) {
    log::warn!("{} was not resized: {error}", window.label());
  }
}
