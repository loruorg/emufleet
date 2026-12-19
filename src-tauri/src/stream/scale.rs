//! Making a frame as small as the place that shows it.
//!
//! A device frame is up to 1440x3120 pixels. A tile on the fleet stage shows
//! it at a few hundred. Sending the full picture means the webview decodes
//! megabytes it then throws away, for every tile, at every frame. So a stream
//! can name the largest size it will show, and frames above that are decoded
//! here, reduced with a box filter and sent as raw RGBA.
//!
//! A frame that already fits goes out as the PNG it came in as.

use super::Geometry;
use std::io::Cursor;

/// Decoded pixels, four bytes for each pixel, row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgba {
  pub size: Geometry,
  pub pixels: Vec<u8>,
}

/// The largest size with the frame's aspect that fits in `max`. Never larger
/// than the frame, and never zero on an axis.
pub fn fit_within(frame: Geometry, max: Geometry) -> Geometry {
  if !frame.is_usable() || !max.is_usable() {
    return frame;
  }
  if frame.width <= max.width && frame.height <= max.height {
    return frame;
  }
  let scale = (f64::from(max.width) / f64::from(frame.width))
    .min(f64::from(max.height) / f64::from(frame.height));
  let width = (f64::from(frame.width) * scale).round().max(1.0) as u32;
  let height = (f64::from(frame.height) * scale).round().max(1.0) as u32;
  Geometry::new(width.min(max.width), height.min(max.height))
}

/// Decode a PNG to 8-bit RGBA.
pub fn decode_png(bytes: &[u8]) -> Result<Rgba, String> {
  let mut decoder = png::Decoder::new(Cursor::new(bytes));
  decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
  let mut reader = decoder
    .read_info()
    .map_err(|error| format!("the frame is not a PNG this app can read: {error}"))?;
  let size = reader
    .output_buffer_size()
    .ok_or_else(|| "the frame is too large to decode".to_string())?;
  let mut buffer = vec![0u8; size];
  let info = reader
    .next_frame(&mut buffer)
    .map_err(|error| format!("the frame could not be decoded: {error}"))?;
  buffer.truncate(info.buffer_size());
  let geometry = Geometry::new(info.width, info.height);
  let pixels = match info.color_type {
    png::ColorType::Rgba => buffer,
    png::ColorType::Rgb => expand(&buffer, 3, |p| [p[0], p[1], p[2], 255]),
    png::ColorType::GrayscaleAlpha => expand(&buffer, 2, |p| [p[0], p[0], p[0], p[1]]),
    png::ColorType::Grayscale => expand(&buffer, 1, |p| [p[0], p[0], p[0], 255]),
    png::ColorType::Indexed => {
      return Err("the frame kept its palette after expansion".to_string());
    }
  };
  Ok(Rgba {
    size: geometry,
    pixels,
  })
}

fn expand(buffer: &[u8], channels: usize, to_rgba: impl Fn(&[u8]) -> [u8; 4]) -> Vec<u8> {
  let mut out = Vec::with_capacity(buffer.len() / channels * 4);
  for pixel in buffer.chunks_exact(channels) {
    out.extend_from_slice(&to_rgba(pixel));
  }
  out
}

/// Reduce an image to `to` with a box filter: each output pixel is the mean of
/// the source pixels under it. `to` must not be larger than the source.
pub fn downscale(source: &Rgba, to: Geometry) -> Rgba {
  let (sw, sh) = (source.size.width as usize, source.size.height as usize);
  let (tw, th) = (to.width.max(1) as usize, to.height.max(1) as usize);
  if tw >= sw && th >= sh {
    return source.clone();
  }
  let columns = spans(sw, tw);
  let rows = spans(sh, th);
  let mut out = Vec::with_capacity(tw * th * 4);
  let mut sums = vec![0u32; tw * 4];
  for &(y0, y1) in &rows {
    sums.fill(0);
    for sy in y0..y1 {
      let row = &source.pixels[sy * sw * 4..(sy + 1) * sw * 4];
      for (ox, &(x0, x1)) in columns.iter().enumerate() {
        let sum = &mut sums[ox * 4..ox * 4 + 4];
        for pixel in row[x0 * 4..x1 * 4].as_chunks::<4>().0 {
          sum[0] += u32::from(pixel[0]);
          sum[1] += u32::from(pixel[1]);
          sum[2] += u32::from(pixel[2]);
          sum[3] += u32::from(pixel[3]);
        }
      }
    }
    let height = (y1 - y0) as u32;
    for (ox, &(x0, x1)) in columns.iter().enumerate() {
      let count = (x1 - x0) as u32 * height;
      for channel in 0..4 {
        out.push(((sums[ox * 4 + channel] + count / 2) / count) as u8);
      }
    }
  }
  Rgba {
    size: Geometry::new(tw as u32, th as u32),
    pixels: out,
  }
}

/// The source range under each of `to` output cells along one axis. Every
/// range holds at least one source cell.
fn spans(from: usize, to: usize) -> Vec<(usize, usize)> {
  (0..to)
    .map(|index| {
      let start = index * from / to;
      let end = ((index + 1) * from / to).max(start + 1).min(from);
      (start.min(from - 1), end)
    })
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  fn encode(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
      let mut encoder = png::Encoder::new(&mut out, width, height);
      encoder.set_color(png::ColorType::Rgba);
      encoder.set_depth(png::BitDepth::Eight);
      let mut writer = encoder.write_header().expect("header");
      writer.write_image_data(rgba).expect("data");
    }
    out
  }

  #[test]
  fn a_frame_that_fits_keeps_its_size() {
    let frame = Geometry::new(400, 800);
    assert_eq!(fit_within(frame, Geometry::new(400, 800)), frame);
    assert_eq!(fit_within(frame, Geometry::new(1000, 1000)), frame);
  }

  #[test]
  fn a_large_frame_shrinks_to_the_box_with_its_aspect() {
    let fitted = fit_within(Geometry::new(1080, 2400), Geometry::new(480, 480));
    assert_eq!(fitted, Geometry::new(216, 480));
    let landscape = fit_within(Geometry::new(2400, 1080), Geometry::new(480, 480));
    assert_eq!(landscape, Geometry::new(480, 216));
  }

  #[test]
  fn a_png_decodes_to_the_pixels_it_holds() {
    let pixels = [
      255, 0, 0, 255, 0, 255, 0, 255, //
      0, 0, 255, 255, 10, 20, 30, 40,
    ];
    let decoded = decode_png(&encode(2, 2, &pixels)).expect("decode");
    assert_eq!(decoded.size, Geometry::new(2, 2));
    assert_eq!(decoded.pixels, pixels);
  }

  #[test]
  fn text_that_is_not_a_png_is_refused() {
    assert!(decode_png(b"screencap: failed").is_err());
  }

  #[test]
  fn a_box_filter_takes_the_mean_of_each_cell() {
    // 4x2 to 2x1: each output pixel is the mean of a 2x2 block.
    let mut pixels = Vec::new();
    for value in [0u8, 100, 200, 40, 0, 100, 200, 40] {
      pixels.extend_from_slice(&[value, value, value, 255]);
    }
    let source = Rgba {
      size: Geometry::new(4, 2),
      pixels,
    };
    let small = downscale(&source, Geometry::new(2, 1));
    assert_eq!(small.size, Geometry::new(2, 1));
    assert_eq!(small.pixels, vec![50, 50, 50, 255, 120, 120, 120, 255]);
  }

  #[test]
  fn an_uneven_ratio_covers_every_source_cell() {
    let ranges = spans(10, 3);
    assert_eq!(ranges.first().map(|r| r.0), Some(0));
    assert_eq!(ranges.last().map(|r| r.1), Some(10));
    assert!(ranges.iter().all(|(a, b)| b > a));
  }

  #[test]
  fn a_target_as_large_as_the_source_is_a_copy() {
    let source = Rgba {
      size: Geometry::new(1, 1),
      pixels: vec![1, 2, 3, 4],
    };
    assert_eq!(downscale(&source, Geometry::new(1, 1)), source);
  }
}
