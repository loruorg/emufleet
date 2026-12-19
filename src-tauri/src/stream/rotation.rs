//! Display rotation, and the turn from screen pixels to touch-panel pixels.
//!
//! A frame and `input tap` use the rotated screen: a phone turned to
//! landscape gives a 2400x1080 frame, and `input tap 2200 300` lands at
//! (2200, 300). The console's `event mouse` does not. It writes to the touch
//! panel, and the panel does not turn with the screen. Measured on an API 34
//! image at 1080x2400 after one console `rotate` (`mCurrentOrientation=3`),
//! with pointer location on:
//!
//! ```text
//! $ adb emu event mouse 300 200 0 1   → the pointer shows X: 2200.0  Y: 300.0
//! ```
//!
//! So `x = width - 1 - panel_y` and `y = panel_x` on the screen at rotation 3.
//! [`to_panel`] is the inverse, for every rotation, so a console tap lands
//! where a frame pixel says it should.
//!
//! The rotation comes from `dumpsys display`, read one time for each frame
//! size. A turn from portrait to landscape changes the frame size, so the
//! next console gesture reads it again. A half turn (0 to 180) keeps the size
//! and is not seen until the next quarter turn.

use super::input::DevicePoint;
use super::{Geometry, StreamError, from_adb};
use crate::adb::serial::Serial;
use crate::adb::shell::{self, Quoting};
use crate::adb::{Adb, QUICK_TIMEOUT};

/// A display rotation, as Android's `Surface.ROTATION_*` numbers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rotation {
  #[default]
  R0,
  R90,
  R180,
  R270,
}

impl Rotation {
  fn from_number(value: u32) -> Option<Self> {
    match value {
      0 => Some(Self::R0),
      1 => Some(Self::R90),
      2 => Some(Self::R180),
      3 => Some(Self::R270),
      _ => None,
    }
  }
}

/// The rotation in `dumpsys display` output: `mCurrentOrientation=N`.
pub fn parse_rotation(dump: &str) -> Option<Rotation> {
  dump.lines().find_map(|line| {
    let (_, rest) = line.split_once("mCurrentOrientation=")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    Rotation::from_number(digits.parse().ok()?)
  })
}

/// Turn a point on the rotated screen into a point on the touch panel.
///
/// `screen` is the frame size, which is already rotated. The panel is the
/// screen before the rotation.
pub fn to_panel(point: DevicePoint, screen: Geometry, rotation: Rotation) -> DevicePoint {
  let (last_x, last_y) = screen.last_pixel();
  let x = point.x.min(last_x);
  let y = point.y.min(last_y);
  match rotation {
    Rotation::R0 => DevicePoint::new(x, y),
    Rotation::R90 => DevicePoint::new(last_y - y, x),
    Rotation::R180 => DevicePoint::new(last_x - x, last_y - y),
    Rotation::R270 => DevicePoint::new(y, last_x - x),
  }
}

/// Ask the device for its display rotation.
pub async fn read_rotation(
  device_id: &str,
  adb: &Adb,
  serial: &Serial,
) -> Result<Rotation, StreamError> {
  let script = vec!["dumpsys display | grep -m1 mCurrentOrientation".to_string()];
  let captured = shell::run(adb, serial, &script, Quoting::Raw, QUICK_TIMEOUT)
    .await
    .map_err(|error| from_adb(device_id, "reading the display rotation", error))?;
  parse_rotation(&captured.stdout_text()).ok_or_else(|| {
    StreamError::device(
      device_id,
      "reading the display rotation",
      "dumpsys display has no mCurrentOrientation line",
    )
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  const SCREEN_LANDSCAPE: Geometry = Geometry {
    width: 2400,
    height: 1080,
  };

  #[test]
  fn the_rotation_is_read_from_the_display_dump() {
    assert_eq!(
      parse_rotation("    mCurrentOrientation=3\n"),
      Some(Rotation::R270)
    );
    assert_eq!(
      parse_rotation("a\n  mCurrentOrientation=0 b\n"),
      Some(Rotation::R0)
    );
    assert_eq!(parse_rotation("mCurrentOrientation=7"), None);
    assert_eq!(parse_rotation(""), None);
  }

  /// The live measurement: panel (300, 200) showed at screen (2200, 300) at
  /// rotation 3 on a 1080x2400 panel. The inverse must give the panel point
  /// back, within the one pixel that the screen edge costs.
  #[test]
  fn rotation_three_matches_the_live_measurement() {
    let panel = to_panel(
      DevicePoint::new(2200, 300),
      SCREEN_LANDSCAPE,
      Rotation::R270,
    );
    assert_eq!(panel, DevicePoint::new(300, 199));
  }

  #[test]
  fn no_rotation_is_the_identity() {
    let screen = Geometry::new(1080, 2400);
    let point = DevicePoint::new(10, 20);
    assert_eq!(to_panel(point, screen, Rotation::R0), point);
  }

  #[test]
  fn every_corner_stays_on_the_panel() {
    for rotation in [Rotation::R0, Rotation::R90, Rotation::R180, Rotation::R270] {
      let screen = match rotation {
        Rotation::R90 | Rotation::R270 => SCREEN_LANDSCAPE,
        _ => Geometry::new(1080, 2400),
      };
      for (x, y) in [(0, 0), (2399, 0), (0, 1079), (2399, 1079), (5000, 5000)] {
        let panel = to_panel(DevicePoint::new(x, y), screen, rotation);
        assert!(panel.x < 1080 && panel.y < 2400, "{rotation:?} {panel:?}");
      }
    }
  }

  #[test]
  fn a_half_turn_mirrors_both_axes() {
    let screen = Geometry::new(1080, 2400);
    assert_eq!(
      to_panel(DevicePoint::new(0, 0), screen, Rotation::R180),
      DevicePoint::new(1079, 2399)
    );
  }

  #[test]
  fn a_quarter_turn_moves_the_top_left_to_the_bottom_left() {
    assert_eq!(
      to_panel(DevicePoint::new(0, 0), SCREEN_LANDSCAPE, Rotation::R90),
      DevicePoint::new(1079, 0)
    );
  }
}
