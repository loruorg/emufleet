//! Screenshot replies for agents: scaled to a width, as PNG or JPEG. A
//! full-size PNG of a phone screen is over a megabyte, and a model reads a
//! smaller JPEG as well.

use base64::Engine as _;
use image::ImageFormat;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use serde::Deserialize;

/// JPEG quality when the caller names none.
pub const DEFAULT_QUALITY: u8 = 80;
/// The narrowest width a caller may ask for.
pub const MIN_WIDTH: u32 = 64;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
  #[default]
  Png,
  Jpeg,
}

impl Format {
  pub fn mime(self) -> &'static str {
    match self {
      Self::Png => "image/png",
      Self::Jpeg => "image/jpeg",
    }
  }
}

/// An encoded image for a reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fitted {
  pub base64: String,
  pub mime: &'static str,
  pub width: u32,
  pub height: u32,
  pub bytes: usize,
}

/// `png` no wider than `max_width`, kept in proportion, in `format`. A PNG
/// that needs no scaling is passed on as it is.
pub fn fit(
  png: &[u8],
  max_width: Option<u32>,
  format: Format,
  quality: u8,
) -> Result<Fitted, String> {
  let unreadable = |e: image::ImageError| format!("The screenshot could not be read: {e}");
  let decoded = image::load_from_memory_with_format(png, ImageFormat::Png).map_err(unreadable)?;
  let wide = max_width.is_some_and(|max| decoded.width() > max);
  if !wide && format == Format::Png {
    return Ok(encoded(
      png.to_vec(),
      format,
      decoded.width(),
      decoded.height(),
    ));
  }
  let picture = match max_width {
    Some(max) if wide => {
      let height =
        (u64::from(decoded.height()) * u64::from(max) / u64::from(decoded.width())).max(1);
      decoded.resize_exact(
        max,
        u32::try_from(height).unwrap_or(u32::MAX),
        FilterType::Triangle,
      )
    }
    _ => decoded,
  };
  let mut bytes = Vec::new();
  let written = match format {
    Format::Png => picture.write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png),
    Format::Jpeg => picture
      .to_rgb8()
      .write_with_encoder(JpegEncoder::new_with_quality(
        &mut bytes,
        quality.clamp(1, 100),
      )),
  };
  written.map_err(|e| format!("The screenshot could not be encoded: {e}"))?;
  Ok(encoded(bytes, format, picture.width(), picture.height()))
}

fn encoded(bytes: Vec<u8>, format: Format, width: u32, height: u32) -> Fitted {
  Fitted {
    base64: base64::engine::general_purpose::STANDARD.encode(&bytes),
    mime: format.mime(),
    width,
    height,
    bytes: bytes.len(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn png(width: u32, height: u32) -> Vec<u8> {
    let picture = image::RgbImage::from_fn(width, height, |x, y| image::Rgb([x as u8, y as u8, 7]));
    let mut bytes = Vec::new();
    picture
      .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
      .expect("encode");
    bytes
  }

  #[test]
  fn a_png_that_fits_is_passed_on_unchanged() {
    let source = png(40, 80);
    let fitted = fit(&source, Some(100), Format::Png, DEFAULT_QUALITY).expect("fit");
    assert_eq!(fitted.bytes, source.len());
    assert_eq!((fitted.width, fitted.height), (40, 80));
    assert_eq!(fitted.mime, "image/png");
  }

  #[test]
  fn a_wide_picture_is_scaled_in_proportion_and_can_be_jpeg() {
    let fitted = fit(&png(400, 800), Some(100), Format::Jpeg, 60).expect("fit");
    assert_eq!((fitted.width, fitted.height), (100, 200));
    assert_eq!(fitted.mime, "image/jpeg");
    let bytes = base64::engine::general_purpose::STANDARD
      .decode(&fitted.base64)
      .expect("base64");
    assert_eq!(&bytes[..2], &[0xff, 0xd8], "a JPEG start marker");
  }

  #[test]
  fn junk_is_an_error() {
    assert!(fit(b"not a png", None, Format::Png, DEFAULT_QUALITY).is_err());
  }
}
