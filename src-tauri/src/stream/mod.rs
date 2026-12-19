//! Live device tiles and input injection: the backend for one fleet canvas.
//!
//! One canvas with every device on it, in place of one OS window per device:
//! a frame feed per device that the UI can lay out as tiles, and an input
//! path that takes a click in *tile* space and lands it on the right pixel of
//! the right device.
//!
//! # Two frame sources
//!
//! When the emulator has its gRPC service ([`crate::grpc`]), the emulator
//! pushes a frame each time the screen changes ([`push`]): measured 40 frames
//! a second during a drag, 1.3 ms old on arrival at a tile size, and about
//! 80 ms from a key press to the changed frame. A still screen sends nothing.
//!
//! Without it, a frame is one `adb exec-out screencap -p` ([`frames`]).
//! Measured on this machine (platform-tools 36.0.0-13206524,
//! `sdk_gphone64_arm64` on Android 36, 1080x2424):
//!
//! ```text
//! $ time adb -s emulator-5554 exec-out screencap -p > /dev/null
//! real 0.57 / 0.57 / 0.54 / 0.57 / 0.56      → ~1.8 fps ceiling for ONE device
//! $ adb -s emulator-5554 exec-out screencap -p | wc -c
//! 1395923      (PNG, 1080x2424, file(1): "PNG image data, 8-bit/color RGBA")
//! $ adb -s emulator-5554 exec-out screencap | wc -c
//! 10471696     (raw RGBA; 0.43 s on-device, but 7.5x the bytes on the wire)
//! ```
//!
//! So a single full-resolution PNG can cost over half a second and 1.4 MB
//! before the host has done anything at all. It varies with the picture — the
//! same device on a flat UI screen delivered 135–215 ms and 148–192 KB a frame
//! — but the wallpapered case above is the one to design against. The rate
//! controller in [`frames`] **backs off** rather than queueing when a device
//! cannot keep up: a live run on the busy screen watched it settle from 2.00
//! fps to 1.11 and climb back to 1.73 on its own.
//! [`frames::Frame::effective_fps`] reports what a device is actually
//! delivering, so the UI never claims a rate the device is not meeting.
//!
//! Both sources write the same frames to the same channel, so the UI does not
//! know which one ran.
//!
//! `screenrecord webrtc` is deliberately **not** used. Its own help says
//! `Sharing will happen on only one handle`, so it cannot fan out to a grid.
//!
//! # Layout
//!
//! - [`frames`] — adb capture, rate control, retries and the stream registry.
//! - [`push`] — frames pushed by the emulator's gRPC service.
//! - [`scale`] — a frame reduced to the size the webview shows.
//! - [`wire`] — the bytes a frame becomes on its Tauri channel.
//! - [`input`] — the tile-space to device-space transform, and the
//!   injection paths.
//! - [`touch`] — touch and keys through gRPC.
//! - [`rotation`] — screen pixels to touch-panel pixels for the console.
//! - [`driver`] — one ordered input queue for each running device.
//! - [`sync`] — sync groups: one input broadcast to many devices.

pub mod driver;
pub mod frames;
pub mod input;
pub mod push;
pub mod rotation;
pub mod scale;
pub mod sync;
pub mod touch;
pub mod wire;

use crate::adb::AdbError;
use crate::adb::serial::SerialError;
use crate::console::ConsoleError;
use serde::{Deserialize, Serialize};
use std::fmt;

/// The pixel size of a device's screen, as the device itself reports it.
///
/// **Always taken from a captured frame, never from `wm size`.** Measured:
///
/// ```text
/// $ adb -s emulator-5554 shell settings put system user_rotation 1
/// $ adb -s emulator-5554 shell wm size
/// Physical size: 1080x2424            ← unchanged by the rotation
/// $ adb -s emulator-5554 exec-out screencap -p | file -
/// PNG image data, 2424 x 1080         ← the frame DID rotate
///
/// $ adb -s emulator-5554 shell wm size 720x1600
/// $ adb -s emulator-5554 shell wm size
/// Physical size: 1080x2424
/// Override size: 720x1600             ← two lines, and the frame follows THIS
/// ```
///
/// `wm size` tracks neither rotation nor its own override in the first line, so
/// a transform built on it puts every tap in the wrong place the moment a
/// device is turned sideways. The frame is the coordinate space the user is
/// clicking on, and it is the coordinate space `input tap` and the console's
/// `event mouse` both use — proved in [`input`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Geometry {
  pub width: u32,
  pub height: u32,
}

impl Geometry {
  pub fn new(width: u32, height: u32) -> Self {
    Self { width, height }
  }

  /// True when both dimensions are non-zero, which is the only case a
  /// transform can be built from.
  pub fn is_usable(self) -> bool {
    self.width > 0 && self.height > 0
  }

  /// The last addressable pixel on each axis.
  ///
  /// Not a pedantic detail. Measured with `getevent` while driving the console:
  /// `event mouse 1080 2424` on a 1080x2424 screen emits `ABS_MT_POSITION_X`
  /// and `_Y` of `0x7fff` — the **maximum** of the touchscreen's `0..32767`
  /// range, i.e. one step past the last pixel — and `event mouse 2000 5000`
  /// emits `0xed07` and `0x10804`, which are outside the range entirely and are
  /// **not clamped by the emulator**. Clamping to `width - 1` / `height - 1` is
  /// this crate's job.
  pub fn last_pixel(self) -> (u32, u32) {
    (self.width.saturating_sub(1), self.height.saturating_sub(1))
  }
}

impl fmt::Display for Geometry {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{}x{}", self.width, self.height)
  }
}

/// Which path carried an input event to the device.
///
/// Reported on every injection rather than hidden, because the two paths are
/// not equivalent and a user debugging "my text came out wrong" needs to know
/// which one ran. See [`input`] for the measurements behind each choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InputPath {
  /// The emulator's gRPC service: `sendTouch`, `sendKey`.
  Grpc,
  /// The emulator console: `event mouse`, `event text`.
  Console,
  /// `adb shell input …`.
  Adb,
}

impl fmt::Display for InputPath {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Grpc => f.write_str("the emulator's gRPC service"),
      Self::Console => f.write_str("the emulator console"),
      Self::Adb => f.write_str("adb shell input"),
    }
  }
}

/// Why something in this module could not be done.
///
/// Every variant names what was attempted, on which device, and what the tool
/// said. "Failed" is not an error message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum StreamError {
  /// No device with that id in `devices.json`.
  UnknownDevice { device_id: String },
  /// The device is not running, so there is nothing to capture or type into.
  NotRunning { device: String },
  /// The console port now belongs to a different emulator, or nothing answered.
  WrongDevice { detail: String },
  /// A caller-supplied value was rejected before anything was sent.
  Rejected { detail: String },
  /// The capture or the injection itself failed, with the tool's own words.
  Device {
    device_id: String,
    attempted: String,
    detail: String,
  },
  /// Nothing has told us how big this device's screen is yet.
  UnknownGeometry { device_id: String },
  /// A stream was asked for that is not running, or started twice.
  StreamState { detail: String },
  /// A sync group could not be used as asked.
  Sync { detail: String },
}

impl StreamError {
  /// A device-scoped failure carrying what was attempted and what came back.
  pub fn device(
    device_id: impl Into<String>,
    attempted: impl Into<String>,
    detail: impl Into<String>,
  ) -> Self {
    Self::Device {
      device_id: device_id.into(),
      attempted: attempted.into(),
      detail: detail.into(),
    }
  }

  pub fn rejected(detail: impl Into<String>) -> Self {
    Self::Rejected {
      detail: detail.into(),
    }
  }

  pub fn sync(detail: impl Into<String>) -> Self {
    Self::Sync {
      detail: detail.into(),
    }
  }

  pub fn stream_state(detail: impl Into<String>) -> Self {
    Self::StreamState {
      detail: detail.into(),
    }
  }
}

impl fmt::Display for StreamError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::UnknownDevice { device_id } => write!(
        f,
        "There is no device called {device_id:?} in this fleet, so nothing was done."
      ),
      Self::NotRunning { device } => write!(
        f,
        "{device} is not running. Start it before streaming it or sending it input."
      ),
      Self::WrongDevice { detail } => write!(f, "{detail}"),
      Self::Rejected { detail } => write!(f, "{detail}"),
      Self::Device {
        device_id,
        attempted,
        detail,
      } => write!(f, "{attempted} on {device_id} failed: {detail}"),
      Self::UnknownGeometry { device_id } => write!(
        f,
        "The screen size of {device_id} is not known yet, so a tile coordinate cannot be turned \
         into a device pixel. Start its stream, or send the frame size with the event."
      ),
      Self::StreamState { detail } => write!(f, "{detail}"),
      Self::Sync { detail } => write!(f, "{detail}"),
    }
  }
}

impl std::error::Error for StreamError {}

/// Commands hand the frontend a string, so this is the one conversion they need.
impl From<StreamError> for String {
  fn from(error: StreamError) -> Self {
    error.to_string()
  }
}

impl From<SerialError> for StreamError {
  fn from(error: SerialError) -> Self {
    match error {
      SerialError::NotRunning { device } => Self::NotRunning { device },
      other => Self::WrongDevice {
        detail: other.to_string(),
      },
    }
  }
}

/// An adb failure keeps the device id and the verb, so the message says which
/// device and what was being attempted rather than just what adb printed.
pub fn from_adb(device_id: &str, attempted: &str, error: AdbError) -> StreamError {
  match error {
    AdbError::Serial(e) => e.into(),
    AdbError::Rejected(detail) => StreamError::Rejected { detail },
    other => StreamError::device(device_id, attempted, other.to_string()),
  }
}

/// A console failure, with the same framing.
pub fn from_console(device_id: &str, attempted: &str, error: ConsoleError) -> StreamError {
  StreamError::device(device_id, attempted, error.message)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::console::ConsoleErrorKind;

  #[test]
  fn geometry_reports_the_last_addressable_pixel_not_the_size() {
    // `event mouse 1080 2424` on a 1080x2424 screen emits the touchscreen's
    // maximum ABS value, one step past the last pixel. The clamp target is
    // therefore width-1, not width.
    let geometry = Geometry::new(1080, 2424);
    assert_eq!(geometry.last_pixel(), (1079, 2423));
    assert!(geometry.is_usable());
  }

  #[test]
  fn a_zero_dimension_is_never_usable_and_never_underflows() {
    assert!(!Geometry::new(0, 100).is_usable());
    assert!(!Geometry::new(100, 0).is_usable());
    assert_eq!(Geometry::new(0, 0).last_pixel(), (0, 0));
  }

  #[test]
  fn a_geometry_reads_as_the_size_a_user_would_recognise() {
    assert_eq!(Geometry::new(1080, 2424).to_string(), "1080x2424");
    assert_eq!(Geometry::new(2424, 1080).to_string(), "2424x1080");
  }

  #[test]
  fn geometry_round_trips_as_camel_case_json() {
    let json = serde_json::to_string(&Geometry::new(720, 1600)).expect("encode");
    assert_eq!(json, r#"{"width":720,"height":1600}"#);
    let back: Geometry = serde_json::from_str(&json).expect("decode");
    assert_eq!(back, Geometry::new(720, 1600));
  }

  #[test]
  fn every_error_names_the_device_and_what_was_attempted() {
    let error = StreamError::device("dev-1", "screencap", "device offline");
    let message = error.to_string();
    assert!(message.contains("dev-1"), "{message}");
    assert!(message.contains("screencap"), "{message}");
    assert!(message.contains("device offline"), "{message}");
  }

  #[test]
  fn an_unknown_geometry_tells_the_caller_how_to_fix_it() {
    let message = StreamError::UnknownGeometry {
      device_id: "dev-1".to_string(),
    }
    .to_string();
    assert!(message.contains("dev-1"), "{message}");
    assert!(message.contains("Start its stream"), "{message}");
  }

  #[test]
  fn errors_serialise_with_a_kind_the_frontend_can_branch_on() {
    let json = serde_json::to_value(StreamError::NotRunning {
      device: "My Pixel".to_string(),
    })
    .expect("encode");
    assert_eq!(json["kind"], "notRunning");
    assert_eq!(json["device"], "My Pixel");
  }

  /// A stopped device must read as "start it first", not as a mysterious
  /// wrong-device warning, so the two `SerialError`s are mapped apart.
  #[test]
  fn a_stopped_device_and_a_reused_port_map_to_different_errors() {
    let stopped: StreamError = SerialError::NotRunning {
      device: "My Pixel".to_string(),
    }
    .into();
    assert!(matches!(stopped, StreamError::NotRunning { .. }));

    let reused: StreamError = SerialError::WrongAvd {
      serial: "emulator-5554".to_string(),
      expected: "a".to_string(),
      found: "b".to_string(),
    }
    .into();
    let StreamError::WrongDevice { detail } = reused else {
      panic!("a reused port must read as a wrong device");
    };
    assert!(detail.contains("emulator-5554"), "{detail}");
  }

  #[test]
  fn an_adb_rejection_stays_a_rejection_rather_than_a_device_failure() {
    let error = from_adb(
      "dev-1",
      "input tap",
      AdbError::Rejected("bad argv".to_string()),
    );
    assert!(matches!(error, StreamError::Rejected { .. }), "{error:?}");
    assert_eq!(error.to_string(), "bad argv");
  }

  #[test]
  fn a_console_refusal_keeps_the_emulators_own_words() {
    let error = from_console(
      "dev-1",
      "event mouse",
      ConsoleError::new(ConsoleErrorKind::Refused, "argument missing"),
    );
    let message = error.to_string();
    assert!(message.contains("argument missing"), "{message}");
    assert!(message.contains("event mouse"), "{message}");
  }

  #[test]
  fn an_input_path_says_which_transport_in_plain_words() {
    assert_eq!(InputPath::Console.to_string(), "the emulator console");
    assert_eq!(InputPath::Adb.to_string(), "adb shell input");
    assert_eq!(
      serde_json::to_string(&InputPath::Console).expect("encode"),
      "\"console\""
    );
  }

  #[test]
  fn errors_convert_to_the_string_a_command_returns() {
    let text: String = StreamError::UnknownDevice {
      device_id: "nope".to_string(),
    }
    .into();
    assert!(text.contains("nope"), "{text}");
  }
}
