//! How a frame crosses to the webview: raw bytes on a Tauri channel.
//!
//! A Tauri event is JSON, so a frame used to travel as base64 text inside a
//! JSON string: a third larger, encoded here, parsed and decoded there. A
//! [`tauri::ipc::Channel`] carries bytes as they are. Each frame is one
//! message: a fixed header of [`HEADER_LEN`] bytes, then the pixels. A
//! problem or the end of a stream is a small JSON message on the same
//! channel, so one stream has one ordered pipe.
//!
//! The header, little-endian:
//!
//! ```text
//! 0   u8   format version, 1
//! 1   u8   pixels: 0 none (screen unchanged), 1 PNG, 2 RGBA
//! 2   u8   flags: bit 0 = the stream has backed off
//! 3   u8   0
//! 4   u32  stream id
//! 8   u32  sequence number in the stream
//! 12  u32  pixel width   (0 when there are no pixels)
//! 16  u32  pixel height
//! 20  u32  device frame width
//! 24  u32  device frame height
//! 28  u32  captured PNG size in bytes
//! 32  u32  capture time, ms
//! 36  u32  wait for a capture slot, ms
//! 40  f32  rate achieved, frames a second
//! 44  f32  rate asked for
//! 48       pixels
//! ```

use super::Geometry;
use super::frames::{Frame, FrameProblem, FrameSink, Pixels, StreamStopped};
use serde::Serialize;
use tauri::ipc::{Channel, InvokeResponseBody};

/// Bytes before the pixels.
pub const HEADER_LEN: usize = 48;
const VERSION: u8 = 1;

/// Write one frame as the bytes a channel message carries.
pub fn encode_frame(frame: &Frame) -> Vec<u8> {
  let (kind, size, pixels): (u8, Geometry, &[u8]) = match &frame.pixels {
    Pixels::Unchanged => (0, Geometry::new(0, 0), &[]),
    Pixels::Png(bytes) => (1, frame.source, bytes),
    Pixels::Rgba(rgba) => (2, rgba.size, &rgba.pixels),
  };
  let mut out = Vec::with_capacity(HEADER_LEN + pixels.len());
  out.extend_from_slice(&[VERSION, kind, u8::from(frame.backed_off), 0]);
  for value in [
    frame.stream_id,
    frame.seq,
    size.width,
    size.height,
    frame.source.width,
    frame.source.height,
    saturate(frame.byte_len as u64),
    saturate(frame.capture_ms),
    saturate(frame.wait_ms),
  ] {
    out.extend_from_slice(&value.to_le_bytes());
  }
  out.extend_from_slice(&(frame.effective_fps as f32).to_le_bytes());
  out.extend_from_slice(&(frame.requested_fps as f32).to_le_bytes());
  debug_assert_eq!(out.len(), HEADER_LEN);
  out.extend_from_slice(pixels);
  out
}

fn saturate(value: u64) -> u32 {
  u32::try_from(value).unwrap_or(u32::MAX)
}

/// A JSON message on a stream's channel.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Notice<'a> {
  Problem(&'a FrameProblem),
  Stopped(&'a StreamStopped),
}

/// A sink that writes to the channel the webview opened for this stream.
pub struct ChannelSink {
  channel: Channel<InvokeResponseBody>,
}

impl ChannelSink {
  pub fn new(channel: Channel<InvokeResponseBody>) -> Self {
    Self { channel }
  }

  fn send(&self, body: InvokeResponseBody) {
    if let Err(error) = self.channel.send(body) {
      log::warn!("could not send on a stream channel: {error}");
    }
  }

  fn notice(&self, notice: &Notice<'_>) {
    match serde_json::to_string(notice) {
      Ok(json) => self.send(InvokeResponseBody::Json(json)),
      Err(error) => log::warn!("could not encode a stream notice: {error}"),
    }
  }
}

impl FrameSink for ChannelSink {
  fn frame(&self, frame: Frame) {
    self.send(InvokeResponseBody::Raw(encode_frame(&frame)));
  }

  fn problem(&self, event: FrameProblem) {
    self.notice(&Notice::Problem(&event));
  }

  fn stopped(&self, event: StreamStopped) {
    self.notice(&Notice::Stopped(&event));
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::stream::frames::StopReason;
  use crate::stream::scale::Rgba;

  fn frame(pixels: Pixels) -> Frame {
    Frame {
      stream_id: 7,
      seq: 3,
      source: Geometry::new(1080, 2400),
      pixels,
      byte_len: 123_456,
      capture_ms: 210,
      wait_ms: 4,
      effective_fps: 1.5,
      requested_fps: 2.0,
      backed_off: true,
    }
  }

  fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("four bytes"))
  }

  fn f32_at(bytes: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("four bytes"))
  }

  #[test]
  fn a_png_frame_carries_its_header_and_the_bytes_as_they_are() {
    let bytes = encode_frame(&frame(Pixels::Png(vec![9, 8, 7])));
    assert_eq!(bytes.len(), HEADER_LEN + 3);
    assert_eq!(&bytes[..4], &[1, 1, 1, 0]);
    assert_eq!(u32_at(&bytes, 4), 7);
    assert_eq!(u32_at(&bytes, 8), 3);
    assert_eq!((u32_at(&bytes, 12), u32_at(&bytes, 16)), (1080, 2400));
    assert_eq!((u32_at(&bytes, 20), u32_at(&bytes, 24)), (1080, 2400));
    assert_eq!(u32_at(&bytes, 28), 123_456);
    assert_eq!(u32_at(&bytes, 32), 210);
    assert_eq!(u32_at(&bytes, 36), 4);
    assert!((f32_at(&bytes, 40) - 1.5).abs() < f32::EPSILON);
    assert!((f32_at(&bytes, 44) - 2.0).abs() < f32::EPSILON);
    assert_eq!(&bytes[HEADER_LEN..], &[9, 8, 7]);
  }

  #[test]
  fn a_scaled_frame_names_its_own_size_and_the_devices() {
    let rgba = Rgba {
      size: Geometry::new(2, 1),
      pixels: vec![1; 8],
    };
    let bytes = encode_frame(&frame(Pixels::Rgba(rgba)));
    assert_eq!(bytes[1], 2);
    assert_eq!((u32_at(&bytes, 12), u32_at(&bytes, 16)), (2, 1));
    assert_eq!((u32_at(&bytes, 20), u32_at(&bytes, 24)), (1080, 2400));
    assert_eq!(bytes.len(), HEADER_LEN + 8);
  }

  #[test]
  fn an_unchanged_frame_is_the_header_alone() {
    let bytes = encode_frame(&frame(Pixels::Unchanged));
    assert_eq!(bytes.len(), HEADER_LEN);
    assert_eq!(bytes[1], 0);
    assert_eq!((u32_at(&bytes, 12), u32_at(&bytes, 16)), (0, 0));
  }

  #[test]
  fn notices_are_tagged_for_the_webview() {
    let problem = FrameProblem {
      device_id: "a".to_string(),
      stream_id: 2,
      seq: 5,
      message: "offline".to_string(),
      consecutive_failures: 3,
      retry_in_ms: 2000,
    };
    let json = serde_json::to_value(Notice::Problem(&problem)).expect("encode");
    assert_eq!(json["kind"], "problem");
    assert_eq!(json["retryInMs"], 2000);
    let stopped = StreamStopped {
      device_id: "a".to_string(),
      stream_id: 2,
      frames: 4,
      reason: StopReason::DeviceStopped,
      detail: None,
    };
    let json = serde_json::to_value(Notice::Stopped(&stopped)).expect("encode");
    assert_eq!(json["kind"], "stopped");
    assert_eq!(json["reason"], "deviceStopped");
  }
}
