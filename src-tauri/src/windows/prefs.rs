//! What each device window keeps between runs: pinned on top, full screen, its
//! place, and how round its screen is. In `device-windows.json` beside `config.json`, by device id.

use super::frame::Place;
use crate::store::atomic_json;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};
use tauri::{Runtime, WebviewWindow};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowPrefs {
  /// Always on top of other windows.
  #[serde(default)]
  pub pinned: bool,
  #[serde(default)]
  pub full_screen: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
struct Kept {
  #[serde(flatten)]
  prefs: WindowPrefs,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  place: Option<Place>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  corner: Option<f64>,
}

struct Store {
  path: PathBuf,
  windows: BTreeMap<String, Kept>,
}

impl Store {
  /// Change what one window keeps, and write the file. A window with the
  /// defaults is not stored.
  fn change(&mut self, device_id: &str, change: impl FnOnce(&mut Kept)) -> Result<(), String> {
    let mut kept = self.windows.get(device_id).copied().unwrap_or_default();
    change(&mut kept);
    if kept == Kept::default() {
      self.windows.remove(device_id);
    } else {
      self.windows.insert(device_id.to_string(), kept);
    }
    atomic_json::write_json(&self.path, &self.windows)
  }
}

fn store() -> MutexGuard<'static, Store> {
  static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
  STORE
    .get_or_init(|| {
      let path = crate::paths::config_dir().join("device-windows.json");
      let (windows, warning) =
        atomic_json::load_json::<BTreeMap<String, Kept>>(&path, &atomic_json::now_stamp())
          .into_parts();
      if let Some(warning) = warning {
        log::error!("device-windows.json {warning}");
      }
      Mutex::new(Store {
        path,
        windows: windows.unwrap_or_default(),
      })
    })
    .lock()
    .unwrap_or_else(|e| e.into_inner())
}

/// The device a window label shows.
pub fn device_of_label(label: &str) -> Result<&str, String> {
  label
    .strip_prefix(super::DEVICE_PREFIX)
    .ok_or_else(|| format!("The window {label} does not show a device."))
}

/// What a device's window keeps.
pub fn get(device_id: &str) -> WindowPrefs {
  store()
    .windows
    .get(device_id)
    .map(|kept| kept.prefs)
    .unwrap_or_default()
}

/// Keep a device window's choices.
pub fn put(device_id: &str, prefs: WindowPrefs) -> Result<(), String> {
  store().change(device_id, |kept| kept.prefs = prefs)
}

/// How round the corners are that a device draws, from the last time it ran.
pub fn corner(device_id: &str) -> Option<f64> {
  store().windows.get(device_id).and_then(|kept| kept.corner)
}

/// Keep how round the corners are that a device draws.
pub fn put_corner(device_id: &str, corner: f64) -> Result<(), String> {
  let mut store = store();
  if store.windows.get(device_id).and_then(|kept| kept.corner) == Some(corner) {
    return Ok(());
  }
  store.change(device_id, |kept| kept.corner = Some(corner))
}

/// Where a device's window was, and how large.
pub fn place(device_id: &str) -> Option<Place> {
  store().windows.get(device_id).and_then(|kept| kept.place)
}

/// Keep where a device's window is.
pub fn put_place(device_id: &str, place: Place) -> Result<(), String> {
  let mut store = store();
  if store.windows.get(device_id).and_then(|kept| kept.place) == Some(place) {
    return Ok(());
  }
  store.change(device_id, |kept| kept.place = Some(place))
}

/// Give a window the choices. Full screen first: on macOS a window that
/// leaves full screen loses its level, so the pin is set after it.
pub fn apply<R: Runtime>(window: &WebviewWindow<R>, prefs: WindowPrefs) -> Result<(), String> {
  window
    .set_fullscreen(prefs.full_screen)
    .map_err(|e| e.to_string())?;
  window
    .set_always_on_top(prefs.pinned)
    .map_err(|e| e.to_string())
}

/// What a window shows now, for a window that the OS took out of full screen
/// (the green button, a keyboard shortcut). Only full screen is read: macOS
/// reports a pinned window in full screen as not on top, and the OS never
/// unpins a window by itself.
pub fn read<R: Runtime>(window: &WebviewWindow<R>, kept: WindowPrefs) -> WindowPrefs {
  WindowPrefs {
    pinned: kept.pinned,
    full_screen: window.is_fullscreen().unwrap_or(kept.full_screen),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_a_device_window_has_prefs() {
    assert_eq!(device_of_label("device-abc"), Ok("abc"));
    assert!(device_of_label(super::super::MAIN).is_err());
    assert!(device_of_label("fleet").is_err());
  }

  #[test]
  fn prefs_written_before_a_field_existed_still_load() {
    let prefs: WindowPrefs = serde_json::from_str("{}").expect("empty");
    assert_eq!(prefs, WindowPrefs::default());
    let prefs: WindowPrefs =
      serde_json::from_str(r#"{"pinned":true,"fullScreen":true}"#).expect("full");
    assert!(prefs.pinned && prefs.full_screen);
  }

  #[test]
  fn a_window_remembers_its_choices_and_forgets_the_defaults() {
    let id = "prefs-test-device";
    let pinned = WindowPrefs {
      pinned: true,
      full_screen: false,
    };
    put(id, pinned).expect("put");
    assert_eq!(get(id), pinned);
    put(id, WindowPrefs::default()).expect("reset");
    assert!(!store().windows.contains_key(id));
  }

  #[test]
  fn a_choice_and_a_place_do_not_replace_each_other() {
    let id = "prefs-test-place";
    let spot = Place {
      center: Some((400.0, 300.0)),
      long: 720.0,
    };
    put_place(id, spot).expect("place");
    put(
      id,
      WindowPrefs {
        pinned: true,
        full_screen: false,
      },
    )
    .expect("put");
    assert_eq!(place(id), Some(spot));
    assert!(get(id).pinned);

    let old: Kept = serde_json::from_str(r#"{"pinned":true,"fullScreen":false}"#).expect("old");
    assert!(old.prefs.pinned && old.place.is_none());
  }
}
