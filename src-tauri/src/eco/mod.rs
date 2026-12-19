//! Eco mode: a device that no window shows uses less of the host.
//!
//! A device is shown while a window that is visible and not minimized streams
//! its screen. The pages stream only what they show: a hidden window, the
//! main window on another tab and a device off the wall stream nothing (see
//! `src/hooks/stream-plan.ts`). So the frame streams say which devices are
//! shown, and this module needs no word from the pages.
//!
//! With eco mode on, a running device that has not been shown for
//! [`GRACE`] gets a lower process priority ([`priority`]), and a stream in a
//! window that is not visible drops to [`ECO_FPS`]. Both come back at the
//! next tick after the device shows again.
//!
//! Each device can also have a frame rate limit for its live view, eco mode
//! or not. It caps every stream of the device.
//!
//! Measured on this machine (emulator 36.6.11, an API 34 arm64 image, 4
//! cores), host CPU of the emulator process: see `docs/performance.md`.

pub mod priority;
pub mod watch;

use crate::store::atomic_json;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

/// How long a device must be out of sight before its priority goes down. A
/// tab switch and back does not change anything.
pub const GRACE: Duration = Duration::from_secs(5);

/// The rate of a stream in a window that is not visible, with eco mode on.
pub const ECO_FPS: f64 = 1.0;

/// The frame rate limits the UI offers, besides no limit.
pub const FPS_LIMITS: [f64; 5] = [1.0, 5.0, 10.0, 15.0, 24.0];

/// The eco settings, in `eco.json` beside `config.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EcoSettings {
  /// Lower the priority of devices that no window shows.
  #[serde(default)]
  pub eco_mode: bool,
  /// The live view frame rate limit of each device, by device id.
  #[serde(default)]
  pub fps_limits: BTreeMap<String, f64>,
}

/// What a device gets from the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Level {
  Normal,
  Background,
}

/// The level of a running device. `hidden_for` is how long it has not been
/// shown, `None` while it is shown. Pure.
pub fn level(eco_mode: bool, hidden_for: Option<Duration>) -> Level {
  match hidden_for {
    Some(hidden) if eco_mode && hidden >= GRACE => Level::Background,
    _ => Level::Normal,
  }
}

/// The rate a stream runs at: what its page asked for, under the device's
/// limit, and under [`ECO_FPS`] in a window that is not visible while eco mode
/// is on. Pure.
pub fn stream_fps(asked: f64, limit: Option<f64>, window_shown: bool, eco_mode: bool) -> f64 {
  let capped = limit.map_or(asked, |limit| asked.min(limit));
  if eco_mode && !window_shown {
    capped.min(ECO_FPS)
  } else {
    capped
  }
}

/// Refuse a limit that is not one the UI offers. Pure.
pub fn validate_limit(limit: Option<f64>) -> Result<(), String> {
  match limit {
    None => Ok(()),
    Some(fps) if FPS_LIMITS.contains(&fps) => Ok(()),
    Some(fps) => Err(format!(
      "{fps} fps is not a frame rate limit. Use one of {}, or no limit.",
      FPS_LIMITS
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
    )),
  }
}

struct State {
  settings: EcoSettings,
  path: PathBuf,
  /// What each page asked for, by window and device, before any cap.
  asked: HashMap<(String, String), f64>,
}

fn state() -> MutexGuard<'static, State> {
  static STATE: OnceLock<Mutex<State>> = OnceLock::new();
  STATE
    .get_or_init(|| {
      let path = crate::paths::config_dir().join("eco.json");
      let (settings, warning) =
        atomic_json::load_json::<EcoSettings>(&path, &atomic_json::now_stamp()).into_parts();
      if let Some(warning) = warning {
        log::error!("eco.json {warning}");
      }
      Mutex::new(State {
        settings: settings.unwrap_or_default(),
        path,
        asked: HashMap::new(),
      })
    })
    .lock()
    .unwrap_or_else(|e| e.into_inner())
}

/// The eco settings now.
pub fn settings() -> EcoSettings {
  state().settings.clone()
}

/// Change the settings and write them.
pub fn update(change: impl FnOnce(&mut EcoSettings)) -> Result<EcoSettings, String> {
  let mut state = state();
  let mut next = state.settings.clone();
  change(&mut next);
  atomic_json::write_json(&state.path, &next)?;
  state.settings = next.clone();
  Ok(next)
}

/// The rate to start or retune a stream at. Keeps what the page asked for,
/// so a later change of limit or visibility can go back to it.
pub fn fps_for(window: &str, device_id: &str, asked: f64) -> f64 {
  let mut state = state();
  state
    .asked
    .insert((window.to_string(), device_id.to_string()), asked);
  stream_fps(
    asked,
    state.settings.fps_limits.get(device_id).copied(),
    true,
    state.settings.eco_mode,
  )
}

/// What the page asked for on a stream, if this module saw it.
fn asked(window: &str, device_id: &str) -> Option<f64> {
  state()
    .asked
    .get(&(window.to_string(), device_id.to_string()))
    .copied()
}

/// Forget a device that stopped.
pub fn forget(device_id: &str) {
  state().asked.retain(|(_, device), _| device != device_id);
  watch::forget(device_id);
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_device_goes_to_the_background_after_the_grace_only_with_eco_mode() {
    assert_eq!(level(true, None), Level::Normal, "shown");
    assert_eq!(level(true, Some(Duration::from_secs(1))), Level::Normal);
    assert_eq!(level(true, Some(GRACE)), Level::Background);
    assert_eq!(level(true, Some(GRACE * 10)), Level::Background);
    assert_eq!(level(false, Some(GRACE * 10)), Level::Normal, "eco off");
  }

  #[test]
  fn a_stream_keeps_under_its_limit_and_slows_down_out_of_sight() {
    assert_eq!(stream_fps(30.0, None, true, true), 30.0);
    assert_eq!(stream_fps(30.0, Some(10.0), true, false), 10.0);
    assert_eq!(
      stream_fps(2.0, Some(10.0), true, false),
      2.0,
      "under the limit"
    );
    assert_eq!(stream_fps(30.0, Some(10.0), false, true), ECO_FPS);
    assert_eq!(
      stream_fps(0.5, None, false, true),
      0.5,
      "a slower rate stays"
    );
    assert_eq!(
      stream_fps(30.0, None, false, false),
      30.0,
      "eco off: a hidden window keeps its rate"
    );
  }

  #[test]
  fn only_the_offered_limits_are_taken() {
    assert!(validate_limit(None).is_ok());
    for fps in FPS_LIMITS {
      assert!(validate_limit(Some(fps)).is_ok(), "{fps}");
    }
    for fps in [0.0, -1.0, 7.0, 31.0, f64::NAN, f64::INFINITY] {
      assert!(validate_limit(Some(fps)).is_err(), "{fps}");
    }
  }

  #[test]
  fn settings_written_before_a_field_existed_still_load() {
    let settings: EcoSettings = serde_json::from_str("{}").expect("empty");
    assert_eq!(settings, EcoSettings::default());
    let settings: EcoSettings =
      serde_json::from_str(r#"{"ecoMode":true,"fpsLimits":{"a":10}}"#).expect("full");
    assert!(settings.eco_mode);
    assert_eq!(settings.fps_limits.get("a"), Some(&10.0));
  }
}
