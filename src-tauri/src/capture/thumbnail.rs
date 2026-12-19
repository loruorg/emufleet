//! Small pictures of captures, for lists and frames.
//!
//! A screenshot is up to 1.4 MB of PNG. The UI kept every one of them as a
//! base64 `data:` URL, about 1.9 MB each, for pictures it shows a few hundred
//! pixels tall. A thumbnail is the same picture with its longest edge at
//! [`MAX_EDGE`], at a few tens of kilobytes. The full picture is read from disk
//! only when a preview opens.

use super::png_data_url;
use crate::stream::{Geometry, scale};

/// The longest edge of a thumbnail, in pixels. Twice the largest frame the UI
/// draws a capture in, for a 2x display.
pub const MAX_EDGE: u32 = 480;

/// Encode RGBA pixels as a PNG. Pure.
fn encode_png(image: &scale::Rgba) -> Result<Vec<u8>, String> {
  let mut out = Vec::new();
  let mut encoder = png::Encoder::new(&mut out, image.size.width, image.size.height);
  encoder.set_color(png::ColorType::Rgba);
  encoder.set_depth(png::BitDepth::Eight);
  let mut writer = encoder
    .write_header()
    .map_err(|error| format!("could not start the thumbnail: {error}"))?;
  writer
    .write_image_data(&image.pixels)
    .map_err(|error| format!("could not write the thumbnail: {error}"))?;
  writer
    .finish()
    .map_err(|error| format!("could not finish the thumbnail: {error}"))?;
  Ok(out)
}

/// A PNG no larger than [`MAX_EDGE`] on its longest side. Pure.
pub fn png_thumbnail(bytes: &[u8]) -> Result<Vec<u8>, String> {
  let image = scale::decode_png(bytes)?;
  let fitted = scale::fit_within(image.size, Geometry::new(MAX_EDGE, MAX_EDGE));
  if fitted == image.size {
    return Ok(bytes.to_vec());
  }
  encode_png(&scale::downscale(&image, fitted))
}

/// A thumbnail as a `data:` URL, or `None` when the bytes are not a PNG this
/// app can read.
pub fn thumbnail_data_url(bytes: &[u8]) -> Option<String> {
  match png_thumbnail(bytes) {
    Ok(thumbnail) => Some(png_data_url(&thumbnail)),
    Err(error) => {
      log::debug!("no thumbnail for a capture: {error}");
      None
    }
  }
}

#[cfg(test)]
mod tests {
  use super::{MAX_EDGE, encode_png, png_thumbnail};
  use crate::stream::{Geometry, scale};

  fn picture(width: u32, height: u32) -> Vec<u8> {
    encode_png(&scale::Rgba {
      size: Geometry::new(width, height),
      pixels: vec![128u8; (width * height * 4) as usize],
    })
    .expect("encode")
  }

  #[test]
  fn a_large_capture_becomes_a_small_png_with_the_same_aspect() {
    let thumbnail = png_thumbnail(&picture(1080, 2400)).expect("thumbnail");
    let decoded = scale::decode_png(&thumbnail).expect("decode");
    assert_eq!(decoded.size.height, MAX_EDGE);
    assert_eq!(decoded.size.width, 216);
  }

  #[test]
  fn a_small_capture_is_kept_as_it_is() {
    let small = picture(100, 200);
    assert_eq!(png_thumbnail(&small).expect("thumbnail"), small);
  }

  #[test]
  fn bytes_that_are_not_a_png_give_no_thumbnail() {
    assert!(super::thumbnail_data_url(b"not a picture").is_none());
  }
}
