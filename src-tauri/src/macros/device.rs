//! Macros on real devices: the target that sends each step through the same
//! commands the device screen uses, and the events the windows hear.
//!
//! Each point goes as a point in a 1 by 1 tile that the screen fills, so the
//! input commands place it on the screen as it is now: any size, any turn.

use super::engine::Target;
use super::model::{Action, Macro, PlayOptions, TouchPhase};
use super::record::{self, Recording};
use super::runs::{DeviceEvent, Run, runs};
use super::store::library;
use crate::capture::screenshot::ScreenshotOptions;
use crate::commands::{self, TilePoint};
use crate::device::{DeviceStatus, DeviceStore};
use crate::stream::input::{Fit, PointerPhase, Tile};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};

/// A device of a run changed: [`DeviceEvent`].
pub const EVENT_DEVICE: &str = "macro-device";
/// The recordings changed: a list of [`Recording`].
pub const EVENT_RECORDING: &str = "macro-recording";
/// The library changed: a list of every [`Macro`].
pub const EVENT_LIBRARY: &str = "macro-library";

/// Where a macro plays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum Where {
  /// These devices.
  Devices { device_ids: Vec<String> },
  /// Every member of a sync group, leader first.
  SyncGroup { group_id: String },
  /// Every running device.
  AllRunning,
}

/// The running devices a target names. A named device that is not running
/// is refused by name.
pub fn resolve(app: &AppHandle, place: &Where) -> Result<Vec<String>, String> {
  let devices = app.state::<DeviceStore>();
  let ids: Vec<String> = match place {
    Where::Devices { device_ids } => device_ids.clone(),
    Where::SyncGroup { group_id } => {
      let group = crate::stream::sync::groups()
        .get(group_id)
        .ok_or_else(|| format!("There is no sync group {group_id:?}."))?;
      group.members().into_iter().map(str::to_string).collect()
    }
    Where::AllRunning => {
      let running: Vec<String> = devices
        .list()
        .into_iter()
        .filter(|device| device.status.is_active())
        .map(|device| device.id)
        .collect();
      if running.is_empty() {
        return Err("No device is running.".to_string());
      }
      return Ok(running);
    }
  };
  for id in &ids {
    let device = devices
      .get(id)
      .ok_or_else(|| format!("There is no device {id:?}."))?;
    if !device.status.is_active() {
      return Err(format!("{} is not running.", device.display_name));
    }
  }
  Ok(ids)
}

/// Play a saved macro.
pub fn play(
  app: &AppHandle,
  macro_id: &str,
  place: &Where,
  options: PlayOptions,
) -> Result<Run, String> {
  let item: Macro = library()
    .find(macro_id)
    .ok_or_else(|| format!("There is no macro {macro_id:?}."))?;
  let ids = resolve(app, place)?;
  let emitter = app.clone();
  let listener = Arc::new(move |event: &DeviceEvent| {
    let _ = emitter.emit(EVENT_DEVICE, event);
  });
  let maker = app.clone();
  runs().start(
    &item,
    &ids,
    options,
    chrono::Utc::now().to_rfc3339(),
    move |id| {
      Arc::new(DeviceTarget {
        app: maker.clone(),
        device_id: id.to_string(),
      }) as Arc<dyn Target>
    },
    listener,
  )
}

/// Tell every window the recordings now.
pub fn emit_recordings(app: &AppHandle) -> Vec<Recording> {
  let list = record::recorder().list();
  let _ = app.emit(EVENT_RECORDING, &list);
  list
}

/// Tell every window the library now.
pub fn emit_library(app: &AppHandle) -> Vec<Macro> {
  let list = library().list();
  let _ = app.emit(EVENT_LIBRARY, &list);
  list
}

/// One device, driven through the input commands.
pub struct DeviceTarget {
  pub app: AppHandle,
  pub device_id: String,
}

fn point(x: f64, y: f64) -> TilePoint {
  TilePoint {
    tile: Tile {
      width: 1.0,
      height: 1.0,
    },
    x,
    y,
    fit: Fit::Fill,
  }
}

fn phase(phase: TouchPhase) -> PointerPhase {
  match phase {
    TouchPhase::Down => PointerPhase::Down,
    TouchPhase::Move => PointerPhase::Move,
    TouchPhase::Up => PointerPhase::Up,
  }
}

impl DeviceTarget {
  async fn send(&self, action: &Action) -> Result<(), String> {
    let id = self.device_id.clone();
    let state = || self.app.state::<DeviceStore>();
    match action.clone() {
      Action::Tap { x, y } => commands::send_touch(id, point(x, y), None, None, state())
        .await
        .map(drop),
      Action::LongPress { x, y, hold_ms } => {
        commands::send_touch(id, point(x, y), Some(hold_ms), None, state())
          .await
          .map(drop)
      }
      Action::Swipe {
        x,
        y,
        to_x,
        to_y,
        duration_ms,
      } => commands::send_swipe(
        id,
        point(x, y),
        point(to_x, to_y),
        Some(duration_ms),
        None,
        state(),
      )
      .await
      .map(drop),
      Action::Scroll { x, y, to_x, to_y } => {
        commands::send_scroll(id, point(x, y), point(to_x, to_y), state())
          .await
          .map(drop)
      }
      Action::Touch {
        phase: touch,
        x,
        y,
        finger,
      } => commands::send_pointer(id, phase(touch), point(x, y), Some(finger), None, state())
        .await
        .map(drop),
      Action::Key {
        key,
        long_press,
        times,
      } => commands::send_key(id, key, Some(long_press), Some(times), None, state())
        .await
        .map(drop),
      Action::Text { text } => commands::send_text(id, text, None, state()).await.map(drop),
      Action::Wait { .. } => Ok(()),
      Action::LaunchApp { package } => {
        let launched = commands::launch_package(id, package, None, None, state()).await?;
        match launched.outcome.error {
          Some(_) => Err(launched.message),
          None => Ok(()),
        }
      }
      Action::Shell { command } => commands::adb_shell(id, vec![command], true, state())
        .await
        .map(drop),
      Action::Screenshot => {
        let options = ScreenshotOptions {
          save: true,
          ..ScreenshotOptions::default()
        };
        commands::take_screenshot(id, Some(options), state())
          .await
          .map(drop)
          .map_err(|error| error.to_string())
      }
    }
  }

  fn check_alive(&self) -> Result<(), String> {
    let device = self
      .app
      .state::<DeviceStore>()
      .get(&self.device_id)
      .ok_or_else(|| "The device was deleted.".to_string())?;
    if device.status.is_active() && device.status != DeviceStatus::Stopping {
      Ok(())
    } else {
      Err(format!("{} stopped.", device.display_name))
    }
  }
}

impl Target for DeviceTarget {
  fn perform<'a>(&'a self, action: &'a Action) -> BoxFuture<'a, Result<(), String>> {
    Box::pin(async move {
      self.check_alive()?;
      self.send(action).await
    })
  }

  fn alive(&self) -> BoxFuture<'_, Result<(), String>> {
    Box::pin(async move { self.check_alive() })
  }
}
