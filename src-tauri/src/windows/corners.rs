//! How round the corners are that Android draws into its own picture.
//!
//! The system image of a phone model paints its round corners in black, larger
//! or smaller per model. A window that shows the picture without a frame must
//! be at least as round, or the black shows on the desktop.

use crate::adb::serial::Serial;
use crate::adb::shell::{self, Quoting};
use crate::adb::{Adb, QUICK_TIMEOUT};
use crate::device::Device;

/// The size of each display, and the corners that Android reports for it.
const SCRIPT: &str = "dumpsys window displays | grep -E 'init=|mRoundedCorners=RoundedCorners'";

/// The corner of a phone is no circle: it starts farther from the corner than
/// its radius says. A circle this much larger covers all of it. Measured on
/// the Pixel models of the Android 16 image, where 1.19 is the largest.
const COVER: f64 = 1.2;

/// The radius of a circle that covers the corners of the first display, as a
/// share of its short side. Zero when Android draws none. Pure.
fn parse(text: &str) -> Option<f64> {
  let mut lines = text.lines();
  let size = lines.find_map(|line| {
    let size = line.split("cur=").nth(1)?.split_whitespace().next()?;
    let (width, height) = size.split_once('x')?;
    Some((width.parse::<f64>().ok()?, height.parse::<f64>().ok()?))
  })?;
  let short = size.0.min(size.1);
  if short <= 0.0 {
    return None;
  }
  let radius = lines
    .take_while(|line| !line.contains("init="))
    .find(|line| line.contains("mRoundedCorners="))
    .map_or(0.0, |line| {
      line
        .split("radius=")
        .skip(1)
        .filter_map(|rest| {
          let digits = rest.split(|c: char| !c.is_ascii_digit()).next()?;
          digits.parse::<f64>().ok()
        })
        .fold(0.0, f64::max)
    });
  Some((radius * COVER / short).min(0.5))
}

/// Ask a running device.
pub async fn read(device: &Device) -> Result<f64, String> {
  let adb = Adb::detect().map_err(|e| e.to_string())?;
  let serial = Serial::for_device(device).map_err(|e| e.to_string())?;
  let captured = shell::run(
    &adb,
    &serial,
    &[SCRIPT.to_string()],
    Quoting::Raw,
    QUICK_TIMEOUT,
  )
  .await
  .map_err(|e| e.to_string())?;
  parse(&captured.stdout_text()).ok_or_else(|| {
    format!(
      "{} did not tell the size of its screen.",
      device.display_name
    )
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  const PIXEL: &str = "    init=1080x2424 422dpi mMinSizeOfResizeableTaskDp=220 cur=1080x2424 app=1080x2424 rng=1080x1080-2424x2424\n      mRoundedCorners=RoundedCorners{[RoundedCorner{position=TopLeft, radius=132, center=Point(132, 132)}, RoundedCorner{position=TopRight, radius=132, center=Point(948, 132)}, RoundedCorner{position=BottomRight, radius=130, center=Point(948, 2292)}, RoundedCorner{position=BottomLeft, radius=130, center=Point(132, 2292)}]}\n";

  #[test]
  fn the_largest_corner_counts_as_a_share_of_the_short_side() {
    let share = parse(PIXEL).expect("share");
    assert!((share - 132.0 * COVER / 1080.0).abs() < 1e-9, "{share}");
    let sideways = PIXEL.replace("cur=1080x2424", "cur=2424x1080");
    assert_eq!(parse(&sideways), Some(share), "a turn changes nothing");
  }

  #[test]
  fn a_screen_without_round_corners_has_none() {
    assert_eq!(
      parse("  init=1600x2560 320dpi cur=2560x1600 app=1x1\n"),
      Some(0.0)
    );
    let zero = PIXEL
      .replace("radius=132", "radius=0")
      .replace("radius=130", "radius=0");
    assert_eq!(parse(&zero), Some(0.0));
  }

  #[test]
  fn the_corners_of_another_display_do_not_count() {
    let two = format!("  init=1840x2208 420dpi cur=1840x2208 app=1x1\n{PIXEL}");
    assert_eq!(parse(&two), Some(0.0));
  }

  #[test]
  fn an_answer_without_a_size_is_no_answer() {
    assert_eq!(parse(""), None);
    assert_eq!(parse("Can't find service: window"), None);
  }
}
