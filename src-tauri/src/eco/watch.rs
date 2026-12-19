//! The eco tick: once a second, which devices are shown, and what each one
//! gets.
//!
//! Every lock is taken and released inside a plain function, so no guard is
//! held across an `.await`.

use super::{Level, level, priority, settings, stream_fps};
use crate::device::{Device, DeviceStatus, DeviceStore};
use crate::stream::frames::{self, streams};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const TICK: Duration = Duration::from_secs(1);

/// Sent when a device goes to the background or comes back.
pub const EVENT: &str = "device-eco";

/// The payload of [`EVENT`], and one row of `eco_state`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceLevel {
  pub id: String,
  pub level: Level,
}

/// What the tick knows about one device.
#[derive(Debug, Default)]
struct Seen {
  /// When it was last shown. `None` while no tick has seen it shown.
  hidden_since: Option<Instant>,
  /// The level the process has now.
  applied: Option<Level>,
}

fn seen() -> MutexGuard<'static, HashMap<String, Seen>> {
  static SEEN: OnceLock<Mutex<HashMap<String, Seen>>> = OnceLock::new();
  SEEN
    .get_or_init(Mutex::default)
    .lock()
    .unwrap_or_else(|e| e.into_inner())
}

/// Forget a device that stopped. Its next run starts at normal priority.
pub fn forget(device_id: &str) {
  seen().remove(device_id);
}

/// The devices in the background now.
pub fn levels() -> Vec<DeviceLevel> {
  seen()
    .iter()
    .filter_map(|(id, seen)| {
      seen.applied.map(|level| DeviceLevel {
        id: id.clone(),
        level,
      })
    })
    .collect()
}

/// Start the tick. Call it once, from `.setup()`.
pub fn spawn(app: AppHandle) {
  tauri::async_runtime::spawn(async move {
    loop {
      tick(&app).await;
      tokio::time::sleep(TICK).await;
    }
  });
}

/// The windows that are visible and not minimized, by label.
fn shown_windows(app: &AppHandle) -> HashSet<String> {
  app
    .webview_windows()
    .into_iter()
    .filter(|(_, window)| {
      window.is_visible().unwrap_or(true) && !window.is_minimized().unwrap_or(false)
    })
    .map(|(label, _)| label)
    .collect()
}

/// A level change the tick has to make on a process.
struct Change {
  device: Device,
  level: Level,
}

/// Which levels change. Updates the record of what each device was seen as.
/// Pure but for the registry.
fn plan(devices: &[Device], shown: &HashSet<String>, eco_mode: bool, now: Instant) -> Vec<Change> {
  let mut seen = seen();
  let mut changes = Vec::new();
  for device in devices {
    if device.status != DeviceStatus::Running || crate::vmstate::is_paused(device) {
      continue;
    }
    let entry = seen.entry(device.id.clone()).or_default();
    if shown.contains(&device.id) {
      entry.hidden_since = None;
    } else if entry.hidden_since.is_none() {
      entry.hidden_since = Some(now);
    }
    let wanted = level(
      eco_mode,
      entry.hidden_since.map(|since| now.duration_since(since)),
    );
    // A device starts at normal priority, so nothing is done until it first
    // has to go down.
    let current = entry.applied.unwrap_or(Level::Normal);
    if wanted != current {
      changes.push(Change {
        device: device.clone(),
        level: wanted,
      });
    }
  }
  changes
}

async fn tick(app: &AppHandle) {
  let settings = settings();
  let windows = shown_windows(app);
  let running = streams().list();

  // Streams: each one at its page's rate, under its device's limit, and slow
  // in a window that is not visible.
  for stream in &running {
    let window_shown = windows.contains(&stream.window);
    let asked = super::asked(&stream.window, &stream.device_id).unwrap_or(stream.requested_fps);
    let fps = stream_fps(
      asked,
      settings.fps_limits.get(&stream.device_id).copied(),
      window_shown,
      settings.eco_mode,
    );
    // Compared as whole milliseconds, which is how a stream keeps its
    // interval: 30 fps is 33 ms, which reads back as 30.3 fps.
    if let Ok(interval) = frames::interval_for_fps(fps)
      && interval_changes(interval, stream.requested_fps)
    {
      streams().set_rate(&stream.window, &stream.device_id, interval);
    }
  }

  let shown: HashSet<String> = running
    .iter()
    .filter(|stream| windows.contains(&stream.window))
    .map(|stream| stream.device_id.clone())
    .collect();
  let devices = app.state::<DeviceStore>().list();
  let changes = plan(&devices, &shown, settings.eco_mode, Instant::now());
  for change in changes {
    apply(app, change).await;
  }
}

/// True when a stream at `current_fps` does not run at `interval` yet.
/// A retune wakes the stream, so an equal one is not sent. Pure.
fn interval_changes(interval: Duration, current_fps: f64) -> bool {
  if current_fps <= 0.0 {
    return true;
  }
  let current = (1000.0 / current_fps).round();
  // Whole milliseconds, far below 2^52, so the cast is exact.
  let wanted = interval.as_millis() as f64;
  (current - wanted).abs() >= 1.0
}

async fn apply(app: &AppHandle, change: Change) {
  let Change { device, level } = change;
  let avd_dir = crate::avd::edit::avd_dir(&crate::paths::devices_dir(), &device.avd_name);
  let child = app
    .try_state::<crate::emulator::EmulatorStore>()
    .and_then(|store| {
      store
        .processes
        .lock()
        .ok()
        .and_then(|procs| procs.get(&device.instance_id).map(std::process::Child::id))
    });
  let Some(pid) = priority::qemu_pid(&avd_dir).or(child) else {
    // No process to change. Record the level so the tick does not ask again.
    record(&device.id, level);
    return;
  };
  let result = tauri::async_runtime::spawn_blocking(move || priority::apply(level, pid))
    .await
    .unwrap_or_else(|error| Err(error.to_string()));
  match result {
    Ok(()) => log::info!("{} is at {level:?} priority", device.display_name),
    Err(error) => log::warn!(
      "could not set {} to {level:?} priority: {error}",
      device.display_name
    ),
  }
  // Recorded either way: a tool that failed once fails again, and the tick
  // must not spawn it each second.
  record(&device.id, level);
  let event = DeviceLevel {
    id: device.id.clone(),
    level,
  };
  if let Err(error) = app.emit(EVENT, &event) {
    log::warn!("could not send {EVENT}: {error}");
  }
}

fn record(device_id: &str, level: Level) {
  if let Some(entry) = seen().get_mut(device_id) {
    entry.applied = Some(level);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn running(id: &str) -> Device {
    Device {
      id: id.to_string(),
      status: DeviceStatus::Running,
      port: 5554,
      ..Device::default()
    }
  }

  #[test]
  fn a_hidden_device_goes_down_after_the_grace_and_comes_back_when_shown() {
    let device = running("eco-test-a");
    let devices = vec![device.clone()];
    let shown = HashSet::from([device.id.clone()]);
    let hidden = HashSet::new();
    let start = Instant::now();

    assert!(plan(&devices, &shown, true, start).is_empty());
    assert!(plan(&devices, &hidden, true, start).is_empty(), "grace");
    let down = plan(&devices, &hidden, true, start + super::super::GRACE);
    assert_eq!(down.len(), 1);
    assert_eq!(down[0].level, Level::Background);
    record(&device.id, Level::Background);

    let up = plan(&devices, &shown, true, start + super::super::GRACE * 2);
    assert_eq!(up.len(), 1);
    assert_eq!(up[0].level, Level::Normal, "back at once when shown");
    record(&device.id, Level::Normal);
    forget(&device.id);
  }

  #[test]
  fn eco_off_brings_every_device_back() {
    let device = running("eco-test-b");
    let devices = vec![device.clone()];
    let hidden = HashSet::new();
    let start = Instant::now();
    plan(&devices, &hidden, true, start);
    let down = plan(&devices, &hidden, true, start + super::super::GRACE);
    assert_eq!(down[0].level, Level::Background);
    record(&device.id, Level::Background);

    let up = plan(&devices, &hidden, false, start + super::super::GRACE * 2);
    assert_eq!(up.len(), 1);
    assert_eq!(up[0].level, Level::Normal);
    forget(&device.id);
  }

  #[test]
  fn a_stream_is_retuned_only_when_its_interval_changes() {
    let at = |fps: f64| frames::interval_for_fps(fps).expect("fps");
    // 30 fps runs at 33 ms, which reads back as 30.3 fps.
    assert!(!interval_changes(at(30.0), 1000.0 / 33.0));
    assert!(!interval_changes(at(2.0), 2.0));
    assert!(interval_changes(at(1.0), 1000.0 / 33.0));
    assert!(interval_changes(at(30.0), 1.0));
  }

  #[test]
  fn a_stopped_device_is_left_alone() {
    let device = Device {
      status: DeviceStatus::Stopped,
      ..running("eco-test-c")
    };
    let start = Instant::now();
    assert!(
      plan(
        std::slice::from_ref(&device),
        &HashSet::new(),
        true,
        start + Duration::from_secs(60)
      )
      .is_empty()
    );
    assert!(seen().get(&device.id).is_none());
  }
}
