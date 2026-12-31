//! Size and place of the open device windows. The page says which shape its
//! screen has; this module gives the window that shape and keeps where it is.
//!
//! No system can hold this shape while it resizes a window, so the app drags
//! the edges ([`drag`]): on Windows and macOS from the page, where the window
//! is not resizable for the system, and on X11 from [`super::linux`]. On
//! Wayland the compositor does it, and [`fit`] settles the size after it.

use super::frame::{Edge, Place, Rect, Shape, same_ratio};
use super::{DEVICE_PREFIX, MAIN, prefs};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, Monitor, PhysicalPosition, PhysicalSize, Runtime, WebviewWindow};

/// True where the page drags the edges, not the system.
pub const PAGE_EDGES: bool = !cfg!(target_os = "linux");

/// A window that rests this long is written to the prefs.
const REST: Duration = Duration::from_millis(400);

/// What is known of an open device window.
#[derive(Debug, Clone, Copy)]
struct Held {
  ratio: f64,
  floats: bool,
  /// The size it had when it last had the shape.
  size: (f64, f64),
  /// Where a drag of an edge started.
  drag: Option<Rect>,
  /// The last move or resize, while its place is not written yet.
  moved: Option<Instant>,
}

fn held() -> MutexGuard<'static, HashMap<String, Held>> {
  static HELD: OnceLock<Mutex<HashMap<String, Held>>> = OnceLock::new();
  HELD
    .get_or_init(Mutex::default)
    .lock()
    .unwrap_or_else(|e| e.into_inner())
}

/// The shape that an open device window keeps, at this scale.
fn shape_of(label: &str, scale: f64) -> Option<Shape> {
  let held = held();
  let window = held.get(label)?;
  Some(Shape::new(window.ratio, scale, window.floats))
}

/// Whether the desktop shows through the window around the screen.
pub fn floats(label: &str) -> bool {
  held().get(label).is_none_or(|window| window.floats)
}

fn rect<R: Runtime>(window: &WebviewWindow<R>) -> Result<Rect, String> {
  let at = window.outer_position().map_err(|e| e.to_string())?;
  let size = window.inner_size().map_err(|e| e.to_string())?;
  Ok(Rect {
    x: f64::from(at.x),
    y: f64::from(at.y),
    width: f64::from(size.width),
    height: f64::from(size.height),
  })
}

fn work_area(monitor: &Monitor) -> Rect {
  let area = monitor.work_area();
  Rect {
    x: f64::from(area.position.x),
    y: f64::from(area.position.y),
    width: f64::from(area.size.width),
    height: f64::from(area.size.height),
  }
}

/// The display that a window is on, or the main one.
fn display<R: Runtime>(window: &WebviewWindow<R>) -> Result<Monitor, String> {
  window
    .current_monitor()
    .ok()
    .flatten()
    .or_else(|| window.primary_monitor().ok().flatten())
    .ok_or_else(|| "No display was found for the window.".to_string())
}

/// True while the system decides the size: full screen, maximized, or in the
/// task bar.
pub fn system_sized<R: Runtime>(window: &WebviewWindow<R>) -> bool {
  window.is_fullscreen().unwrap_or(false)
    || window.is_maximized().unwrap_or(false)
    || window.is_minimized().unwrap_or(false)
}

fn put<R: Runtime>(window: &WebviewWindow<R>, from: Option<Rect>, to: Rect) -> Result<(), String> {
  #[cfg(target_os = "linux")]
  if from.is_some() {
    return super::linux::put(window, to);
  }
  // In one turn of the main thread, so the two changes show as one.
  let target = window.clone();
  window
    .run_on_main_thread(move || {
      if from.is_none_or(|from| !from.same_size((to.width, to.height))) {
        let _ = target.set_size(PhysicalSize::new(to.width as u32, to.height as u32));
      }
      if from.is_none_or(|from| (from.x, from.y) != (to.x, to.y)) {
        let _ = target.set_position(PhysicalPosition::new(to.x as i32, to.y as i32));
      }
    })
    .map_err(|e| e.to_string())
}

/// Give a new window that is not shown yet its size and place: where it was
/// last time, or beside the main window.
pub fn open<R: Runtime>(
  app: &AppHandle<R>,
  window: &WebviewWindow<R>,
  ratio: f64,
  floats: bool,
  kept: Option<Place>,
) -> Result<(), String> {
  let main = app.get_webview_window(MAIN);
  let there = kept.and_then(|place| {
    let center = place.center?;
    let monitor = window
      .monitor_from_point(center.0, center.1)
      .ok()
      .flatten()?;
    Some((center, place.long, monitor))
  });
  let to = if let Some((center, long, monitor)) = there {
    let scale = monitor.scale_factor();
    Shape::new(ratio, scale, floats).centered(
      center,
      long * scale,
      &work_area(&monitor),
    )
  } else {
    let monitor = display(main.as_ref().unwrap_or(window))?;
    let open = held().len();
    let scale = monitor.scale_factor();
    let shape = Shape::new(ratio, scale, floats);
    shape.beside(
      main.as_ref().and_then(|main| rect(main).ok()),
      open,
      kept.map_or(shape.new_long(), |place| place.long * scale),
      &work_area(&monitor),
    )
  };
  held().insert(
    window.label().to_string(),
    Held {
      ratio,
      floats,
      size: (to.width, to.height),
      drag: None,
      moved: None,
    },
  );
  put(window, None, to)
}

/// Give the window the shape of its screen. After a turn of the screen the
/// window turns around its center. After its user changed the size, it takes
/// the nearest size with the shape.
pub fn fit<R: Runtime>(window: &WebviewWindow<R>, ratio: f64) -> Result<(), String> {
  if !(ratio.is_finite() && ratio > 0.0) {
    return Err(format!("{ratio} is not the shape of a screen."));
  }
  if system_sized(window) {
    return Ok(());
  }
  let label = window.label();
  let last = *held()
    .get(label)
    .ok_or_else(|| format!("The window {label} does not show a device."))?;
  let scale = window.scale_factor().map_err(|e| e.to_string())?;
  let now = rect(window)?;
  let area = work_area(&display(window)?);
  let shape = Shape::new(ratio, scale, last.floats);
  let to = if same_ratio(last.ratio, ratio) {
    shape.settled(now, last.size, &area)
  } else {
    let long = Shape::new(last.ratio, scale, last.floats).long((now.width, now.height));
    shape.centered(now.center(), long, &area)
  };
  if let Some(window) = held().get_mut(label) {
    window.ratio = ratio;
    window.size = (to.width, to.height);
  }
  if to == now {
    return Ok(());
  }
  put(window, Some(now), to)
}

/// Drag an edge by (`dx`, `dy`) logical pixels from where the drag started.
/// `first` starts a drag.
pub fn drag<R: Runtime>(
  window: &WebviewWindow<R>,
  edge: Edge,
  (dx, dy): (f64, f64),
  first: bool,
) -> Result<(), String> {
  if system_sized(window) {
    return Ok(());
  }
  let label = window.label();
  let scale = window.scale_factor().map_err(|e| e.to_string())?;
  let now = rect(window)?;
  let area = work_area(&display(window)?);
  let to = {
    let mut held = held();
    let window = held
      .get_mut(label)
      .ok_or_else(|| format!("The window {label} does not show a device."))?;
    if first {
      window.drag = Some(now);
    }
    let start = window.drag.unwrap_or(now);
    let to = Shape::new(window.ratio, scale, window.floats).dragged(
      start,
      edge,
      (dx * scale, dy * scale),
      &area,
    );
    window.size = (to.width, to.height);
    to
  };
  if to == now {
    return Ok(());
  }
  put(window, Some(now), to)
}

/// The desktop started or stopped to show through windows.
#[cfg(target_os = "linux")]
pub fn set_floats<R: Runtime>(window: &WebviewWindow<R>, floats: bool) -> Result<(), String> {
  let ratio = {
    let mut held = held();
    let Some(window) = held.get_mut(window.label()) else {
      return Ok(());
    };
    window.floats = floats;
    // The room around the screen changed, so no size is right any more.
    window.size = (0.0, 0.0);
    window.ratio
  };
  fit(window, ratio)
}

/// A window moved or changed its size: write its place when it rests.
pub fn note(app: &AppHandle, label: &str) {
  if !label.starts_with(DEVICE_PREFIX) {
    return;
  }
  {
    let mut held = held();
    let Some(window) = held.get_mut(label) else {
      return;
    };
    if window.moved.replace(Instant::now()).is_some() {
      return;
    }
  }
  let (app, label) = (app.clone(), label.to_string());
  tauri::async_runtime::spawn(async move {
    loop {
      tokio::time::sleep(REST).await;
      let Some(moved) = held().get(&label).and_then(|window| window.moved) else {
        return;
      };
      if moved.elapsed() >= REST {
        break;
      }
    }
    if let Some(window) = app.get_webview_window(&label) {
      keep(&window);
    }
  });
}

/// Whether the system tells where a window is on the desktop.
fn knows_place() -> bool {
  #[cfg(target_os = "linux")]
  return !super::linux::on_wayland();
  #[cfg(not(target_os = "linux"))]
  true
}

/// Write where a window is now, if it moved since the last time.
pub fn keep<R: Runtime>(window: &WebviewWindow<R>) {
  let label = window.label();
  let moved = held()
    .get_mut(label)
    .and_then(|window| window.moved.take())
    .is_some();
  let Ok(device_id) = prefs::device_of_label(label) else {
    return;
  };
  if !moved || system_sized(window) {
    return;
  }
  let kept = window
    .scale_factor()
    .map_err(|e| e.to_string())
    .and_then(|scale| {
      let shape = shape_of(label, scale).ok_or("The window is closed.")?;
      prefs::put_place(device_id, shape.place(rect(window)?, knows_place()))
    });
  if let Err(error) = kept {
    log::warn!("the place of {label} was not kept: {error}");
  }
}

/// A window closed.
pub fn forget(label: &str) {
  held().remove(label);
}
