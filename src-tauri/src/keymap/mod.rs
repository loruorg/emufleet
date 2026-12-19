//! Game controls: keymap profiles.
//!
//! A profile is a set of controls placed on the device screen. Positions are
//! fractions of the screen as it shows (0 to 1 on each side), so one profile
//! fits every screen size. The frontend turns a fraction into a tile point
//! with `fit: fill` on a 1 x 1 tile, and the normal input path
//! ([`crate::stream::input::map_tile_point`], then
//! [`crate::stream::rotation::to_panel`]) places it on the panel for the
//! current rotation. So game input reaches sync groups and every hook on the
//! input commands the same way as a click.
//!
//! A profile is for one app (a package name), on all devices or on one. A
//! profile with no package is the fallback for one device. [`pick`] chooses
//! the most specific match for the app in the foreground
//! ([`focused_package`]).
//!
//! Profiles are kept in `keymaps.json` in the data folder, written through
//! [`crate::store::atomic_json`].

pub mod store;

use serde::{Deserialize, Serialize};

/// The most controls one profile may have.
pub const MAX_CONTROLS: usize = 64;
/// The longest profile name.
pub const MAX_NAME: usize = 60;
/// The longest key code (`KeyboardEvent.code`, such as `ShiftLeft`).
const MAX_KEY: usize = 32;
/// The highest gamepad button index of the standard mapping, with room for
/// extra buttons.
const MAX_PAD_BUTTON: u8 = 31;

/// A point as fractions of the screen as it shows.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Fraction {
  pub x: f64,
  pub y: f64,
}

/// A gamepad stick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Stick {
  Left,
  Right,
}

/// What a control does. The key and button are on [`Control`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum Action {
  /// The key taps the point.
  Tap,
  /// A finger is down on the point while the key is down.
  Hold,
  /// The point is tapped `rate` times a second while the key is down.
  Repeat { rate: f64 },
  /// The key plays a swipe from the point to `to` over `ms`.
  Swipe { to: Fraction, ms: u32 },
  /// Four keys (or a stick) move a held finger around the point, inside
  /// `radius` (a fraction of the screen width).
  Joystick {
    radius: f64,
    up: String,
    down: String,
    left: String,
    right: String,
    stick: Option<Stick>,
  },
  /// The key turns aim mode on and off. In aim mode the mouse (or a stick)
  /// moves a held finger from the point, and the finger comes back to the
  /// point when it moves out of `radius`.
  Aim {
    radius: f64,
    sensitivity: f64,
    stick: Option<Stick>,
  },
  /// The left mouse button holds the point while aim mode is on.
  Fire,
}

/// One control on the screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Control {
  pub id: String,
  pub x: f64,
  pub y: f64,
  /// `KeyboardEvent.code` of the key, such as `KeyW`.
  #[serde(default)]
  pub key: Option<String>,
  /// The gamepad button (standard mapping index).
  #[serde(default)]
  pub pad: Option<u8>,
  #[serde(flatten)]
  pub action: Action,
}

/// A set of controls for one app, one device, or both.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
  pub id: String,
  pub name: String,
  /// The app this profile is for. `None` makes it the device's fallback.
  #[serde(default)]
  pub package: Option<String>,
  /// The device this profile is for. `None` is every device.
  #[serde(default)]
  pub device_id: Option<String>,
  pub controls: Vec<Control>,
  #[serde(default)]
  pub updated_at: String,
}

/// How key hints show while controls are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Hints {
  #[default]
  Show,
  /// Shown for a few seconds after the controls turn on, then hidden.
  Fade,
  Hide,
}

/// Settings for all profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
  #[serde(default)]
  pub hints: Hints,
}

/// Everything in `keymaps.json`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Keymaps {
  #[serde(default)]
  pub profiles: Vec<Profile>,
  #[serde(default)]
  pub settings: Settings,
}

/// The file an exported profile is written as.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Exported {
  pub emufleet_keymap: u32,
  pub profile: Profile,
}

/// The version of [`Exported`] this build writes.
pub const EXPORT_VERSION: u32 = 1;

fn fraction(value: f64, what: &str) -> Result<(), String> {
  if value.is_finite() && (0.0..=1.0).contains(&value) {
    Ok(())
  } else {
    Err(format!("{what} must be from 0 to 1, not {value}."))
  }
}

fn within(value: f64, low: f64, high: f64, what: &str) -> Result<(), String> {
  if value.is_finite() && (low..=high).contains(&value) {
    Ok(())
  } else {
    Err(format!("{what} must be from {low} to {high}, not {value}."))
  }
}

fn key_code(code: &str, what: &str) -> Result<(), String> {
  let ok =
    !code.is_empty() && code.len() <= MAX_KEY && code.chars().all(|c| c.is_ascii_alphanumeric());
  if ok {
    Ok(())
  } else {
    Err(format!(
      "{what} has a key code that is not valid: {code:?}."
    ))
  }
}

/// True for a name Android accepts as a package. Pure.
pub fn is_package(name: &str) -> bool {
  name.len() <= 255
    && name.contains('.')
    && name.split('.').all(|part| {
      part
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

impl Control {
  fn check(&self) -> Result<(), String> {
    let what = format!("Control {}", self.id);
    if self.id.is_empty() || self.id.len() > 64 {
      return Err("A control needs an id of 1 to 64 characters.".to_string());
    }
    fraction(self.x, &format!("{what} x"))?;
    fraction(self.y, &format!("{what} y"))?;
    if let Some(key) = &self.key {
      key_code(key, &what)?;
    }
    if let Some(pad) = self.pad
      && pad > MAX_PAD_BUTTON
    {
      return Err(format!(
        "{what} has gamepad button {pad}, above {MAX_PAD_BUTTON}."
      ));
    }
    match &self.action {
      Action::Tap | Action::Hold | Action::Fire => Ok(()),
      Action::Repeat { rate } => within(*rate, 1.0, 30.0, &format!("{what} rate")),
      Action::Swipe { to, ms } => {
        fraction(to.x, &format!("{what} end x"))?;
        fraction(to.y, &format!("{what} end y"))?;
        within(f64::from(*ms), 50.0, 5000.0, &format!("{what} time"))
      }
      Action::Joystick {
        radius,
        up,
        down,
        left,
        right,
        ..
      } => {
        within(*radius, 0.01, 0.5, &format!("{what} radius"))?;
        for code in [up, down, left, right] {
          key_code(code, &what)?;
        }
        Ok(())
      }
      Action::Aim {
        radius,
        sensitivity,
        ..
      } => {
        within(*radius, 0.01, 0.5, &format!("{what} radius"))?;
        within(*sensitivity, 0.1, 10.0, &format!("{what} sensitivity"))
      }
    }
  }
}

impl Profile {
  /// Check a profile from outside (the UI or a file) and tidy its name and
  /// package. Every value the input path uses is in range after this.
  pub fn checked(mut self) -> Result<Self, String> {
    self.name = self.name.trim().to_string();
    if self.name.is_empty() || self.name.chars().count() > MAX_NAME {
      return Err(format!(
        "A profile name must have 1 to {MAX_NAME} characters."
      ));
    }
    self.package = self
      .package
      .map(|package| package.trim().to_string())
      .filter(|package| !package.is_empty());
    if let Some(package) = &self.package
      && !is_package(package)
    {
      return Err(format!("{package:?} is not an Android package name."));
    }
    self.device_id = self.device_id.filter(|id| !id.trim().is_empty());
    if self.package.is_none() && self.device_id.is_none() {
      return Err("A profile needs an app, a device, or both.".to_string());
    }
    if self.controls.len() > MAX_CONTROLS {
      return Err(format!(
        "A profile can have at most {MAX_CONTROLS} controls."
      ));
    }
    let mut ids = std::collections::BTreeSet::new();
    for control in &self.controls {
      control.check()?;
      if !ids.insert(control.id.as_str()) {
        return Err(format!("Two controls have the id {}.", control.id));
      }
    }
    let aims = self
      .controls
      .iter()
      .filter(|control| matches!(control.action, Action::Aim { .. }))
      .count();
    if aims > 1 {
      return Err("A profile can have one aim control only.".to_string());
    }
    Ok(self)
  }
}

/// The profile for `package` on `device_id`: one for the app on this device,
/// else one for the app on every device, else the device's fallback. Pure.
pub fn pick<'a>(
  profiles: &'a [Profile],
  device_id: &str,
  package: Option<&str>,
) -> Option<&'a Profile> {
  let rank = |profile: &Profile| -> Option<u8> {
    let device = profile.device_id.as_deref();
    match (profile.package.as_deref(), package) {
      (Some(wanted), Some(shown)) if wanted == shown => match device {
        Some(id) if id == device_id => Some(0),
        None => Some(1),
        Some(_) => None,
      },
      (None, _) if device == Some(device_id) => Some(2),
      _ => None,
    }
  };
  profiles
    .iter()
    .filter_map(|profile| rank(profile).map(|r| (r, profile)))
    .min_by_key(|(r, _)| *r)
    .map(|(_, profile)| profile)
}

/// The package of the app in the foreground, from `dumpsys` lines that name
/// an activity (`mFocusedApp=ActivityRecord{… u0 com.app/.Main t12}` or
/// `topResumedActivity=…`). Pure.
pub fn focused_package(text: &str) -> Option<String> {
  text
    .lines()
    .filter(|line| {
      line.contains("topResumedActivity")
        || line.contains("mResumedActivity")
        || line.contains("mFocusedApp")
    })
    .find_map(|line| {
      line
        .split_whitespace()
        .filter_map(|token| token.split_once('/'))
        .map(|(package, _)| package.rsplit(['{', '=']).next().unwrap_or(package))
        .find(|package| is_package(package))
        .map(str::to_string)
    })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::stream::Geometry;
  use crate::stream::input::{DevicePoint, Fit, Tile, map_tile_point};
  use crate::stream::rotation::{Rotation, to_panel};

  fn profile(id: &str, package: Option<&str>, device: Option<&str>) -> Profile {
    Profile {
      id: id.to_string(),
      name: id.to_string(),
      package: package.map(str::to_string),
      device_id: device.map(str::to_string),
      controls: Vec::new(),
      updated_at: String::new(),
    }
  }

  fn control(action: Action) -> Control {
    Control {
      id: "c1".to_string(),
      x: 0.5,
      y: 0.5,
      key: Some("KeyF".to_string()),
      pad: Some(0),
      action,
    }
  }

  #[test]
  fn the_most_specific_profile_wins() {
    let profiles = vec![
      profile("fallback", None, Some("dev")),
      profile("app", Some("com.game"), None),
      profile("app-here", Some("com.game"), Some("dev")),
      profile("app-there", Some("com.game"), Some("other")),
    ];
    let pick_id = |device: &str, package: Option<&str>| {
      pick(&profiles, device, package).map(|profile| profile.id.clone())
    };
    assert_eq!(
      pick_id("dev", Some("com.game")).as_deref(),
      Some("app-here")
    );
    assert_eq!(pick_id("third", Some("com.game")).as_deref(), Some("app"));
    assert_eq!(
      pick_id("dev", Some("com.other")).as_deref(),
      Some("fallback")
    );
    assert_eq!(pick_id("dev", None).as_deref(), Some("fallback"));
    assert_eq!(pick_id("third", Some("com.other")), None);
  }

  #[test]
  fn a_profile_survives_a_json_round_trip_in_camel_case() {
    let mut p = profile("p", Some("com.game"), None);
    p.controls.push(control(Action::Swipe {
      to: Fraction { x: 0.9, y: 0.1 },
      ms: 200,
    }));
    let json = serde_json::to_value(&p).unwrap();
    assert_eq!(json["controls"][0]["kind"], "swipe");
    assert_eq!(json["controls"][0]["to"]["x"], 0.9);
    let back: Profile = serde_json::from_value(json).unwrap();
    assert_eq!(back, p);

    let joystick: Control = serde_json::from_str(
      r#"{"id":"j","x":0.2,"y":0.7,"kind":"joystick","radius":0.1,
          "up":"KeyW","down":"KeyS","left":"KeyA","right":"KeyD","stick":"left"}"#,
    )
    .unwrap();
    assert!(matches!(
      joystick.action,
      Action::Joystick {
        stick: Some(Stick::Left),
        ..
      }
    ));
  }

  #[test]
  fn checking_refuses_values_out_of_range() {
    let base = || {
      let mut p = profile("p", Some(" com.game "), None);
      p.name = "  Shooter ".to_string();
      p
    };
    let tidy = base().checked().unwrap();
    assert_eq!(tidy.name, "Shooter");
    assert_eq!(tidy.package.as_deref(), Some("com.game"));

    let mut off_screen = base();
    let mut bad = control(Action::Tap);
    bad.x = 1.5;
    off_screen.controls.push(bad);
    assert!(off_screen.checked().is_err());

    let mut fast = base();
    fast.controls.push(control(Action::Repeat { rate: 500.0 }));
    assert!(fast.checked().is_err());

    let mut nan = base();
    nan.controls.push(control(Action::Aim {
      radius: f64::NAN,
      sensitivity: 1.0,
      stick: None,
    }));
    assert!(nan.checked().is_err());

    let mut odd_key = base();
    let mut keyed = control(Action::Tap);
    keyed.key = Some("Key W;".to_string());
    odd_key.controls.push(keyed);
    assert!(odd_key.checked().is_err());

    assert!(profile("p", None, None).checked().is_err());
    assert!(profile("p", Some("not a package"), None).checked().is_err());

    let mut twice = base();
    twice.controls.push(control(Action::Tap));
    twice.controls.push(control(Action::Hold));
    assert!(twice.checked().is_err());
  }

  #[test]
  fn the_foreground_package_comes_from_the_resumed_activity() {
    let activities =
      "  topResumedActivity=ActivityRecord{e7b1a3c u0 com.example.game/.MainActivity t12}\n";
    assert_eq!(
      focused_package(activities).as_deref(),
      Some("com.example.game")
    );
    let window = "  mCurrentFocus=Window{1 u0 NotificationShade}\n  mFocusedApp=ActivityRecord{9f u0 com.android.settings/.Settings t9}\n";
    assert_eq!(
      focused_package(window).as_deref(),
      Some("com.android.settings")
    );
    assert_eq!(focused_package("mFocusedApp=null\n"), None);
    assert_eq!(focused_package(""), None);
  }

  /// A fraction goes through the same mapping as a click: a 1 x 1 tile with
  /// `fill`, then the panel turn. The panel point must be the same place on
  /// the screen at each rotation.
  #[test]
  fn a_fraction_lands_on_the_same_place_at_each_rotation() {
    let place = |x: f64, y: f64, screen: Geometry, rotation: Rotation| {
      let tile = Tile {
        width: 1.0,
        height: 1.0,
      };
      let mapped = map_tile_point(tile, screen, Fit::Fill, x, y).unwrap();
      to_panel(mapped.point, screen, rotation)
    };
    let portrait = Geometry::new(1080, 2400);
    let landscape = Geometry::new(2400, 1080);
    assert_eq!(
      place(0.25, 0.5, portrait, Rotation::R0),
      DevicePoint::new(270, 1200)
    );
    // The panel stays portrait, so the point turns with the screen.
    assert_eq!(
      place(0.25, 0.5, landscape, Rotation::R90),
      DevicePoint::new(539, 600)
    );
    assert_eq!(
      place(0.25, 0.5, landscape, Rotation::R270),
      DevicePoint::new(540, 1799)
    );
    assert_eq!(
      place(1.0, 1.0, portrait, Rotation::R0),
      DevicePoint::new(1079, 2399)
    );
  }
}
