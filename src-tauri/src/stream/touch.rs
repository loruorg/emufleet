//! Touch and keys through the emulator's gRPC service.
//!
//! `sendTouch` takes touch-panel pixels, as the console's `event mouse` does,
//! so each point is turned to the panel first ([`super::input::Placement`]).
//! Unlike the console it has fingers: each touch has an identifier, and a
//! finger stays down until a touch with pressure 0 lifts it. That is what a
//! live drag and multi-touch need. One call is about 0.3 ms on loopback, so a
//! swipe can send a point each 16 ms and keep its speed.
//!
//! `sendKey` reaches the guest only through a keyboard device, and an AVD with
//! `hw.keyboard=no` has none: measured, `GoHome` did nothing there and moved
//! Settings to the launcher on the same AVD with `hw.keyboard=yes`. So keys
//! use it only on an AVD with a keyboard ([`key_name`]).

use super::input::{DevicePoint, PointerPhase};
use crate::grpc::client::{Controller, GrpcError};
use crate::grpc::control::keyboard_event::KeyEventType;
use crate::grpc::control::{KeyboardEvent, Touch};
use std::time::Duration;

/// The pressure of a finger that is down. Measured: a touch at this pressure
/// opened the app under it, and pressure 0 lifted it.
const PRESSURE: i32 = 1024;

/// The time between two points of a swipe: one frame at 60 Hz.
pub const SWIPE_STEP: Duration = Duration::from_millis(16);

/// The most points one swipe sends.
const MAX_SWIPE_STEPS: u32 = 240;

/// One finger at a panel point. Pure.
pub fn finger(point: DevicePoint, id: u32, down: bool) -> Touch {
  Touch {
    x: i32::try_from(point.x).unwrap_or(i32::MAX),
    y: i32::try_from(point.y).unwrap_or(i32::MAX),
    identifier: i32::try_from(id).unwrap_or(0),
    pressure: if down { PRESSURE } else { 0 },
    ..Touch::default()
  }
}

/// How many steps a swipe of `duration` takes. Pure.
pub fn swipe_steps(duration: Duration) -> u32 {
  let steps = duration.as_millis() / SWIPE_STEP.as_millis().max(1);
  u32::try_from(steps)
    .unwrap_or(MAX_SWIPE_STEPS)
    .clamp(2, MAX_SWIPE_STEPS)
}

/// A finger down, held for `hold`, then up.
pub async fn tap(
  controller: &Controller,
  panel: DevicePoint,
  hold: Duration,
) -> Result<(), GrpcError> {
  controller.touch(vec![finger(panel, 0, true)]).await?;
  if !hold.is_zero() {
    tokio::time::sleep(hold).await;
  }
  controller.touch(vec![finger(panel, 0, false)]).await
}

/// One step of a live gesture for one finger.
pub async fn pointer(
  controller: &Controller,
  phase: PointerPhase,
  panel: DevicePoint,
  id: u32,
) -> Result<(), GrpcError> {
  let down = matches!(phase, PointerPhase::Down | PointerPhase::Move);
  controller.touch(vec![finger(panel, id, down)]).await
}

/// A finger down at the first point, through every point with `gap` between
/// them, resting `rest` at the last, then up.
pub async fn drag(
  controller: &Controller,
  panels: &[DevicePoint],
  gap: Duration,
  rest: Duration,
) -> Result<(), GrpcError> {
  let Some(last) = panels.last() else {
    return Ok(());
  };
  for (index, panel) in panels.iter().enumerate() {
    controller.touch(vec![finger(*panel, 0, true)]).await?;
    if index + 1 < panels.len() && !gap.is_zero() {
      tokio::time::sleep(gap).await;
    }
  }
  if !rest.is_zero() {
    tokio::time::sleep(rest).await;
  }
  controller.touch(vec![finger(*last, 0, false)]).await
}

/// The key value `sendKey` takes for an Android key name, for the keys that
/// have one. `None` for the rest, which go through adb. Pure.
pub fn key_name(android: &str) -> Option<&'static str> {
  Some(match android {
    "HOME" => "GoHome",
    "BACK" => "GoBack",
    "APP_SWITCH" => "AppSwitch",
    "POWER" => "Power",
    "ENTER" => "Enter",
    "DEL" => "Backspace",
    "FORWARD_DEL" => "Delete",
    "TAB" => "Tab",
    "ESCAPE" => "Escape",
    "SPACE" => " ",
    "DPAD_UP" => "ArrowUp",
    "DPAD_DOWN" => "ArrowDown",
    "DPAD_LEFT" => "ArrowLeft",
    "DPAD_RIGHT" => "ArrowRight",
    "MOVE_HOME" => "Home",
    "MOVE_END" => "End",
    "PAGE_UP" => "PageUp",
    "PAGE_DOWN" => "PageDown",
    "VOLUME_UP" => "AudioVolumeUp",
    "VOLUME_DOWN" => "AudioVolumeDown",
    "VOLUME_MUTE" => "AudioVolumeMute",
    _ => return None,
  })
}

/// Press a key `times` times.
pub async fn press(
  controller: &Controller,
  key: &'static str,
  times: u32,
) -> Result<(), GrpcError> {
  for _ in 0..times.max(1) {
    controller
      .key(KeyboardEvent {
        event_type: KeyEventType::Keypress.into(),
        key: key.to_string(),
        ..KeyboardEvent::default()
      })
      .await?;
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_finger_down_has_pressure_and_a_finger_up_has_none() {
    let down = finger(DevicePoint::new(300, 200), 2, true);
    assert_eq!((down.x, down.y, down.identifier), (300, 200, 2));
    assert!(down.pressure > 0);
    assert_eq!(finger(DevicePoint::new(300, 200), 2, false).pressure, 0);
  }

  #[test]
  fn a_swipe_sends_a_point_each_frame_within_bounds() {
    assert_eq!(swipe_steps(Duration::from_millis(320)), 20);
    assert_eq!(swipe_steps(Duration::ZERO), 2);
    assert_eq!(swipe_steps(Duration::from_secs(60)), MAX_SWIPE_STEPS);
  }

  #[test]
  fn navigation_keys_have_key_values_and_unknown_keys_do_not() {
    assert_eq!(key_name("HOME"), Some("GoHome"));
    assert_eq!(key_name("BACK"), Some("GoBack"));
    assert_eq!(key_name("DEL"), Some("Backspace"));
    assert_eq!(key_name("CAMERA"), None);
    assert_eq!(key_name("26"), None);
  }
}
