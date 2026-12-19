//! What the guest screen shows after a turn.
//!
//! `rotate` turns the emulator's physical model, and the `orientation` sensor
//! follows at once (see the parent module). The screen is the guest's choice.
//! Android turns it only when auto-rotate is on, and even then an app or the
//! system can keep one orientation: a home screen locked to portrait, or a
//! phone that never shows upside down. So a turn can move the sensor and leave
//! the screen where it was. This module asks the guest what it shows.
//!
//! # What is read
//!
//! One `adb shell` gives both answers:
//!
//! ```text
//! $ echo auto=$(settings get system accelerometer_rotation); \
//!   dumpsys display | grep -m1 mCurrentOrientation
//! auto=1
//!     mCurrentOrientation=3
//! ```
//!
//! `accelerometer_rotation` is the auto-rotate switch: `1` is on, `0` is off,
//! and `null` (never set) is off, because Android reads a missing value as 0.
//! `mCurrentOrientation` is the display rotation as `Surface.ROTATION_*`
//! numbers. [`crate::stream::rotation`] reads the same line for touch input,
//! and its parser is used here too.
//!
//! # Display numbers and device turns
//!
//! `rotate` turns the device clockwise. One `rotate` from portrait gives a
//! roll of −π/2 on the sensor (measured in the parent module) and
//! `mCurrentOrientation=3` on an API 34 image (measured in
//! [`crate::stream::rotation`]). A device turned clockwise shows its content
//! turned the other way, so display rotation `d` is the device rotation
//! `(4 - d) mod 4`. [`rotation_for_display`] holds that map.
//!
//! # The guest needs time
//!
//! Android waits for the sensor to settle and then animates the turn, so the
//! first read after a `rotate` can still show the old rotation. [`settle`]
//! reads again until the screen follows or a short budget runs out.

use super::Rotation;
use crate::adb::serial::{self, Serial};
use crate::adb::shell::{self, Quoting};
use crate::adb::{Adb, AdbError, QUICK_TIMEOUT};
use crate::stream::rotation::{self as display, Rotation as DisplayRotation};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// One shell line that prints the auto-rotate switch and the display rotation.
const LOOK_SCRIPT: &str = "echo auto=$(settings get system accelerometer_rotation); dumpsys display | grep -m1 mCurrentOrientation";

/// How long to wait for the screen when auto-rotate is on. Android turns the
/// screen within a second of a stable sensor; the rest is margin.
const WAIT_LOCKED: Duration = Duration::from_secs(2);

/// How long to wait when auto-rotate is off. Only an app that reads the sensor
/// itself turns the screen then, so a short look is enough.
const WAIT_AUTO_OFF: Duration = Duration::from_millis(600);

/// The gap between two reads.
const LOOK_STEP: Duration = Duration::from_millis(250);

/// Why the screen did not turn with the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HoldReason {
  /// Auto-rotate is off in Android, so the screen keeps its locked rotation.
  /// Turning auto-rotate on lets it follow.
  AutoRotateOff,
  /// Auto-rotate is on, but the app on screen or Android keeps this
  /// orientation.
  Locked,
}

/// What the guest screen shows, beside where the device faces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Screen {
  /// The screen shows the orientation the device faces.
  Follows,
  /// The screen shows `shows`, and the device faces another way.
  Held { shows: Rotation, reason: HoldReason },
  /// The guest did not answer. `message` says why.
  Unread { message: String },
}

/// The guest's answer: the auto-rotate switch and what the screen shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuestScreen {
  pub auto_rotate: bool,
  pub shows: Rotation,
}

/// The device rotation that a display rotation draws for. See the module docs.
pub fn rotation_for_display(rotation: DisplayRotation) -> Rotation {
  match rotation {
    DisplayRotation::R0 => Rotation::Portrait,
    DisplayRotation::R270 => Rotation::Landscape,
    DisplayRotation::R180 => Rotation::ReversePortrait,
    DisplayRotation::R90 => Rotation::ReverseLandscape,
  }
}

/// Parse the output of [`LOOK_SCRIPT`].
pub fn parse_guest(text: &str) -> Result<GuestScreen, String> {
  let auto = text
    .lines()
    .find_map(|line| line.trim().strip_prefix("auto="))
    .ok_or("the guest did not print the auto-rotate setting")?;
  let auto_rotate = match auto.trim() {
    "1" => true,
    "0" | "null" => false,
    "" => return Err("the guest gave no auto-rotate setting".to_string()),
    other => return Err(format!("the auto-rotate setting is '{other}', not 0 or 1")),
  };
  let shows = display::parse_rotation(text)
    .map(rotation_for_display)
    .ok_or("dumpsys display has no mCurrentOrientation line")?;
  Ok(GuestScreen { auto_rotate, shows })
}

/// Compare what the screen shows with where the device faces.
pub fn judge(facing: Rotation, guest: GuestScreen) -> Screen {
  if guest.shows == facing {
    return Screen::Follows;
  }
  Screen::Held {
    shows: guest.shows,
    reason: if guest.auto_rotate {
      HoldReason::Locked
    } else {
      HoldReason::AutoRotateOff
    },
  }
}

/// Whether to read the screen again after `waited`.
///
/// Only a held screen can still turn. An unread one will not answer better in
/// a quarter second.
pub fn keep_looking(screen: &Screen, waited: Duration) -> bool {
  match screen {
    Screen::Held {
      reason: HoldReason::Locked,
      ..
    } => waited < WAIT_LOCKED,
    Screen::Held {
      reason: HoldReason::AutoRotateOff,
      ..
    } => waited < WAIT_AUTO_OFF,
    Screen::Follows | Screen::Unread { .. } => false,
  }
}

/// `adb` and the serial of the device on this console port.
fn guest(port: u16) -> Result<(Adb, Serial), AdbError> {
  Ok((Adb::detect()?, Serial::for_console_port(port)))
}

pub(super) async fn read_guest(port: u16) -> Result<GuestScreen, String> {
  let (adb, serial) = guest(port).map_err(|error| error.to_string())?;
  let captured = shell::run(
    &adb,
    &serial,
    &[LOOK_SCRIPT.to_string()],
    Quoting::Raw,
    QUICK_TIMEOUT,
  )
  .await
  .map_err(|error| error.to_string())?;
  parse_guest(&captured.stdout_text())
}

/// Read the screen once.
pub async fn look(port: u16, facing: Rotation) -> Screen {
  match read_guest(port).await {
    Ok(guest) => judge(facing, guest),
    Err(message) => Screen::Unread { message },
  }
}

/// Read the screen until it follows the device or the wait runs out.
pub async fn settle(port: u16, facing: Rotation) -> Screen {
  let start = Instant::now();
  loop {
    let screen = look(port, facing).await;
    if !keep_looking(&screen, start.elapsed()) {
      return screen;
    }
    tokio::time::sleep(LOOK_STEP).await;
  }
}

/// Turn on auto-rotate in the guest.
///
/// A write to the guest, so the serial is first proved to be `avd_name`: a
/// console port is a lease that a stopped device gives back.
pub async fn turn_on_auto_rotate(port: u16, avd_name: &str) -> Result<(), AdbError> {
  let (adb, serial) = guest(port)?;
  serial::resolve_for_avd(&adb, &serial, avd_name).await?;
  shell::run_text(
    &adb,
    &serial,
    &["settings", "put", "system", "accelerometer_rotation", "1"],
    QUICK_TIMEOUT,
  )
  .await?;
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::{
    GuestScreen, HoldReason, Screen, WAIT_AUTO_OFF, WAIT_LOCKED, judge, keep_looking, parse_guest,
    rotation_for_display,
  };
  use crate::stream::rotation::Rotation as DisplayRotation;
  use crate::widgets::posture::Rotation;
  use std::time::Duration;

  #[test]
  fn one_clockwise_turn_is_display_rotation_three() {
    // Measured: one `rotate` from portrait gives roll -π/2 (landscape) on the
    // sensor and mCurrentOrientation=3 on the display.
    assert_eq!(
      rotation_for_display(DisplayRotation::R270),
      Rotation::Landscape
    );
    assert_eq!(
      rotation_for_display(DisplayRotation::R0),
      Rotation::Portrait
    );
    assert_eq!(
      rotation_for_display(DisplayRotation::R180),
      Rotation::ReversePortrait
    );
    assert_eq!(
      rotation_for_display(DisplayRotation::R90),
      Rotation::ReverseLandscape
    );
  }

  #[test]
  fn the_guest_answer_parses() {
    let guest = parse_guest("auto=1\n    mCurrentOrientation=3\n").expect("parse");
    assert_eq!(
      guest,
      GuestScreen {
        auto_rotate: true,
        shows: Rotation::Landscape,
      }
    );
  }

  #[test]
  fn a_setting_that_was_never_written_is_off() {
    let guest = parse_guest("auto=null\n  mCurrentOrientation=0\n").expect("parse");
    assert!(!guest.auto_rotate);
    assert_eq!(guest.shows, Rotation::Portrait);
  }

  #[test]
  fn carriage_returns_do_not_break_the_parse() {
    let guest = parse_guest("auto=0\r\n    mCurrentOrientation=2\r\n").expect("parse");
    assert!(!guest.auto_rotate);
    assert_eq!(guest.shows, Rotation::ReversePortrait);
  }

  #[test]
  fn a_missing_display_line_is_an_error() {
    let error = parse_guest("auto=1\n").expect_err("should fail");
    assert!(error.contains("mCurrentOrientation"), "{error}");
  }

  #[test]
  fn a_missing_or_strange_setting_is_an_error() {
    assert!(parse_guest("    mCurrentOrientation=0\n").is_err());
    assert!(parse_guest("auto=\n    mCurrentOrientation=0\n").is_err());
    let error = parse_guest("auto=yes\n    mCurrentOrientation=0\n").expect_err("strange");
    assert!(error.contains("yes"), "{error}");
  }

  #[test]
  fn a_screen_that_shows_the_device_rotation_follows() {
    let guest = GuestScreen {
      auto_rotate: false,
      shows: Rotation::Portrait,
    };
    assert_eq!(judge(Rotation::Portrait, guest), Screen::Follows);
  }

  #[test]
  fn auto_rotate_off_holds_the_screen_and_says_so() {
    let guest = GuestScreen {
      auto_rotate: false,
      shows: Rotation::Portrait,
    };
    assert_eq!(
      judge(Rotation::Landscape, guest),
      Screen::Held {
        shows: Rotation::Portrait,
        reason: HoldReason::AutoRotateOff,
      }
    );
  }

  #[test]
  fn auto_rotate_on_with_a_held_screen_is_a_lock() {
    let guest = GuestScreen {
      auto_rotate: true,
      shows: Rotation::Portrait,
    };
    assert_eq!(
      judge(Rotation::ReversePortrait, guest),
      Screen::Held {
        shows: Rotation::Portrait,
        reason: HoldReason::Locked,
      }
    );
  }

  #[test]
  fn only_a_held_screen_is_read_again_and_only_for_its_budget() {
    let locked = Screen::Held {
      shows: Rotation::Portrait,
      reason: HoldReason::Locked,
    };
    let off = Screen::Held {
      shows: Rotation::Portrait,
      reason: HoldReason::AutoRotateOff,
    };
    assert!(keep_looking(&locked, Duration::ZERO));
    assert!(!keep_looking(&locked, WAIT_LOCKED));
    assert!(keep_looking(&off, Duration::ZERO));
    assert!(!keep_looking(&off, WAIT_AUTO_OFF));
    assert!(WAIT_AUTO_OFF < WAIT_LOCKED);
    assert!(!keep_looking(&Screen::Follows, Duration::ZERO));
    assert!(!keep_looking(
      &Screen::Unread {
        message: "no adb".to_string()
      },
      Duration::ZERO
    ));
  }

  #[test]
  fn the_reply_names_its_kind_for_the_frontend() {
    let held = serde_json::to_value(Screen::Held {
      shows: Rotation::Portrait,
      reason: HoldReason::AutoRotateOff,
    })
    .expect("serialize");
    assert_eq!(held["kind"], "held");
    assert_eq!(held["shows"], "portrait");
    assert_eq!(held["reason"], "autoRotateOff");
    let follows = serde_json::to_value(Screen::Follows).expect("serialize");
    assert_eq!(follows["kind"], "follows");
  }
}
