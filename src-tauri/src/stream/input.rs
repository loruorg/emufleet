//! Turning a click on a tile into a touch on a device.
//!
//! # The coordinate space, measured rather than assumed
//!
//! Both injection paths take **device pixels in the frame's own orientation**,
//! and that was proved on a live emulator rather than read off a wiki.
//!
//! First, what the console actually emits. `getevent` was left running while
//! the console was driven, on a 1080x2424 screen whose touchscreen reports
//! `ABS_MT_POSITION_X/Y: min 0, max 32767`:
//!
//! ```text
//! event mouse    0    0 0 1  →  ABS_X 0x0000 (0)      ABS_Y 0x0000 (0)
//! event mouse  270  606 0 1  →  ABS_X 0x1fff (8191)   ABS_Y 0x1fff (8191)
//! event mouse 1079 2423 0 1  →  ABS_X 0x7fe0 (32736)  ABS_Y 0x7ff1 (32753)
//! event mouse 1080 2424 0 1  →  ABS_X 0x7fff (32767)  ABS_Y 0x7fff (32767)
//! event mouse 2000 5000 0 1  →  ABS_X 0xed07 (60679)  ABS_Y 0x10804 (67588)
//! ```
//!
//! So the emulator maps `pixel / dimension * 32767`, truncated — 270/1080 and
//! 606/2424 are both exactly a quarter, and both come out as 8191. Two
//! consequences this module is built around:
//!
//! - the last addressable pixel is `width - 1`; `width` itself lands on the
//!   maximum ABS value, one step past the screen;
//! - **out-of-range input is not clamped**, it is scaled straight past the end
//!   of the range. Clamping is this crate's job, which is why
//!   [`map_tile_point`] never returns an unclamped point.
//!
//! Second, that the two paths agree. Settings was opened, `uiautomator dump`
//! gave the "All services" tab a centre of `(789, 667)`, and both of these
//! switched to that tab, with an identical node dump afterwards:
//!
//! ```text
//! adb -s emulator-5554 shell input tap 789 667
//! adb -s emulator-5554 emu event mouse 789 667 0 1  (then … 0 0)
//! ```
//!
//! Third, that the space **rotates with the frame**. `wm size` does not:
//!
//! ```text
//! $ settings put system user_rotation 1
//! $ wm size                 → Physical size: 1080x2424   (unchanged!)
//! $ exec-out screencap -p   → PNG image data, 2424 x 1080 (rotated)
//! ```
//!
//! and `uiautomator dump` at `rotation="3"` reported node bounds out to
//! x = 2166, i.e. in the rotated space. The frame is therefore the only correct
//! source of the transform's device dimensions, and this module never asks
//! `wm size`.
//!
//! # Which path carries what, and why
//!
//! The brief's preference order is console first, `adb shell input` second.
//! Measured, that is right for two of the four operations and wrong for the
//! other two, so the choice is made per operation and each one carries its
//! evidence:
//!
//! | operation | path | why |
//! |---|---|---|
//! | tap, live pointer, wheel | console `event mouse`, adb fallback | one pooled TCP round trip, no process spawn, and live while the pointer moves |
//! | swipe | adb `input swipe`, console fallback | the console has no swipe verb; a synthesised one is N round trips with no velocity control |
//! | key | adb `input keyevent` **only** | the console's `event send` is a *different namespace* and did nothing — below |
//! | text | console `event text` with a hardware keyboard, else adb | without a keyboard the console types nothing — below |
//!
//! The console's `event mouse` writes to the touch panel, which does not turn
//! with the screen, so every console point goes through
//! [`super::rotation::to_panel`] first.
//!
//! **Keys.** The console's `event send` takes **Linux** input codes, not
//! Android keycodes: `event codes EV_KEY` lists `KEY_HOME`, `KEY_BACK`,
//! `KEY_POWER`, and `event send EV_KEY:KEYCODE_HOME:1` answers `KO: invalid
//! event code`. Worse, the correctly-spelled version is accepted and does
//! nothing:
//!
//! ```text
//! (Settings in the foreground)
//! $ adb -s emulator-5554 emu event send EV_KEY:KEY_HOME:1 EV_KEY:KEY_HOME:0
//! OK
//! (focus unchanged — Settings still in the foreground)
//! $ adb -s emulator-5554 shell input keyevent HOME
//! (focus moves to NexusLauncherActivity)
//! ```
//!
//! A silent `OK` that changes nothing is the worst possible answer, so keys go
//! through `adb shell input keyevent` and nowhere else.
//!
//! **Text.** The console's `event text` types through the emulator's
//! keyboard device, and an AVD with `hw.keyboard=no` (what this app creates)
//! has none. Measured on API 34, typing into the Settings search field:
//!
//! ```text
//! hw.keyboard=no   $ adb emu event text 'hello'   → OK, the field stays empty
//! hw.keyboard=yes  $ adb emu event text 'hello'   → EditText text = 'hello'
//!                  $ adb emu event text 'X é'     → EditText text = 'helloX é'
//! ```
//!
//! So the console types only on a device with a keyboard. adb types the rest
//! ([`adb_text_script`]): `input text` rewrites `%s` as a space, so the text
//! is cut there, and it types printable ASCII only.
//!
//! # `input`'s exit code is not a success signal
//!
//! Also measured, and the reason [`summarise_input_failure`] exists:
//!
//! ```text
//! $ adb shell "input keyevent BOGUS_KEY"; echo $?   → 0, and silent
//! $ adb shell "input tap -1 -1";          echo $?   → 0, and silent
//! $ adb shell "input bogusverb";          echo $?   → 0, stdout "Unknown command: bogusverb"
//! $ adb shell "input tap abc def";        echo $?   → 255, stderr a Java stack trace
//! ```
//!
//! A bad key name and an off-screen tap both succeed loudly at nothing, which
//! is why coordinates are clamped here and key names are checked against the
//! device's own key layouts before anything is sent.

use super::rotation::{Rotation, to_panel};
use super::touch;
use super::{Geometry, InputPath, StreamError, from_adb, from_console};
use crate::adb::serial::Serial;
use crate::adb::shell::{self, Quoting};
use crate::adb::{Adb, Captured, SHELL_TIMEOUT};
use crate::console::verb::PointerDevice;
use crate::console::{ConsoleTarget, Verb, pool};
use crate::grpc::client::GrpcError;
use crate::grpc::link::Link;
use crate::macros::record as macros;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Longest a tap may be held before release, so a stuck UI cannot pin a finger
/// down for minutes.
pub const MAX_HOLD_MS: u64 = 10_000;

/// Longest an `input swipe` may run. `input swipe` blocks the device shell for
/// its whole duration, so an unbounded value is a wedged command.
pub const MAX_SWIPE_MS: u64 = 30_000;

/// Steps used when a swipe has to be synthesised from console pointer events.
/// Each one is its own round trip, so this trades smoothness against latency.
pub const CONSOLE_SWIPE_STEPS: u32 = 12;

/// Longest text accepted in one call. `event text` and `input text` both send
/// the whole string as a single argument, and a megabyte of it is a mistake
/// rather than a use case.
pub const MAX_TEXT_LEN: usize = 4096;

// ---------------------------------------------------------------------------
// The transform: tile space to device pixels
// ---------------------------------------------------------------------------

/// How the UI fits a frame into its tile.
///
/// The transform has to know, because the inverse of "contain" is not the
/// inverse of "cover": under `Contain` there are bars the user can click that
/// are *not* on the device, and under `Cover` there are device pixels the user
/// cannot reach at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Fit {
  /// The whole frame is visible, letterboxed with bars on two sides. The
  /// default, and what a grid of mixed-aspect devices needs.
  #[default]
  Contain,
  /// The tile is filled and the frame is cropped on two sides.
  Cover,
  /// The frame is stretched to the tile, ignoring its aspect ratio.
  Fill,
}

/// The size of the tile the user clicked in, in whatever units the UI uses.
///
/// Only the ratio to the frame matters, so CSS pixels, device pixels and
/// points all work as long as the click is in the same units.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tile {
  pub width: f64,
  pub height: f64,
}

impl Tile {
  fn validate(self) -> Result<(), StreamError> {
    if !self.width.is_finite() || !self.height.is_finite() {
      return Err(StreamError::rejected(
        "The tile size is not a number, so a click in it cannot be placed on the device.",
      ));
    }
    if self.width <= 0.0 || self.height <= 0.0 {
      return Err(StreamError::rejected(format!(
        "A tile of {}x{} has no area, so there is nothing to map a click onto.",
        self.width, self.height
      )));
    }
    Ok(())
  }
}

/// A point in device pixels, already clamped into the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevicePoint {
  pub x: u32,
  pub y: u32,
}

impl DevicePoint {
  pub fn new(x: u32, y: u32) -> Self {
    Self { x, y }
  }
}

/// The result of mapping one tile point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Mapped {
  /// Where it lands on the device. Always inside the frame.
  pub point: DevicePoint,
  /// False when the click was on a letterbox bar rather than on the picture.
  ///
  /// Kept separate from `point` rather than collapsed into an error, because
  /// the two callers want different things: a fresh tap outside the picture is
  /// a miss and should be dropped, while a drag that wanders off the tile
  /// should keep tracking along the edge — which is what `point` already is.
  pub inside: bool,
}

/// Map a point from tile space to device pixels.
///
/// Pure, and the single most correctness-critical function in this module: an
/// off-by-one here puts every tap on the wrong control. The returned point is
/// always clamped to `0..=width-1` / `0..=height-1`, because the emulator does
/// not clamp for us — `event mouse 2000 5000` on a 1080x2424 screen emits
/// out-of-range ABS values rather than the screen edge.
pub fn map_tile_point(
  tile: Tile,
  frame: Geometry,
  fit: Fit,
  x: f64,
  y: f64,
) -> Result<Mapped, StreamError> {
  tile.validate()?;
  if !frame.is_usable() {
    return Err(StreamError::rejected(format!(
      "A frame of {frame} has no pixels, so a click cannot be placed on it."
    )));
  }
  if !x.is_finite() || !y.is_finite() {
    return Err(StreamError::rejected(
      "The click coordinates are not numbers.",
    ));
  }

  let frame_w = f64::from(frame.width);
  let frame_h = f64::from(frame.height);
  let (frame_x, frame_y) = match fit {
    Fit::Fill => (x / (tile.width / frame_w), y / (tile.height / frame_h)),
    Fit::Contain | Fit::Cover => {
      let sx = tile.width / frame_w;
      let sy = tile.height / frame_h;
      let scale = if matches!(fit, Fit::Contain) {
        sx.min(sy)
      } else {
        sx.max(sy)
      };
      // The picture is centred in the tile: under Contain the offsets are
      // positive (bars), under Cover they are negative (crop).
      let offset_x = (tile.width - frame_w * scale) / 2.0;
      let offset_y = (tile.height - frame_h * scale) / 2.0;
      ((x - offset_x) / scale, (y - offset_y) / scale)
    }
  };

  let inside = frame_x >= 0.0 && frame_x < frame_w && frame_y >= 0.0 && frame_y < frame_h;
  Ok(Mapped {
    point: clamp_to_frame(frame_x, frame_y, frame),
    inside,
  })
}

/// Clamp a real-valued frame coordinate to an addressable pixel.
///
/// `floor` rather than `round`: a click anywhere inside pixel *n* belongs to
/// pixel *n*, and rounding would make the right half of the last pixel land off
/// the screen.
pub fn clamp_to_frame(x: f64, y: f64, frame: Geometry) -> DevicePoint {
  let (max_x, max_y) = frame.last_pixel();
  DevicePoint::new(clamp_axis(x, max_x), clamp_axis(y, max_y))
}

fn clamp_axis(value: f64, max: u32) -> u32 {
  if !value.is_finite() || value <= 0.0 {
    return 0;
  }
  let floored = value.floor();
  if floored >= f64::from(max) {
    return max;
  }
  // Safe: bounded above by `max` (a u32) and below by zero, both checked.
  floored as u32
}

/// A device point as a fraction of its screen, measured from the pixel's
/// centre.
///
/// The centre, not the corner, so that [`denormalize`] round-trips exactly when
/// two devices share a resolution: `floor(((x + 0.5) / w) * w) == x`. Taking
/// the corner would drift a pixel down and left on every hop.
pub fn normalize(point: DevicePoint, frame: Geometry) -> (f64, f64) {
  if !frame.is_usable() {
    return (0.0, 0.0);
  }
  (
    (f64::from(point.x) + 0.5) / f64::from(frame.width),
    (f64::from(point.y) + 0.5) / f64::from(frame.height),
  )
}

/// The inverse of [`normalize`], onto another device's screen.
pub fn denormalize(fraction: (f64, f64), frame: Geometry) -> DevicePoint {
  clamp_to_frame(
    fraction.0 * f64::from(frame.width),
    fraction.1 * f64::from(frame.height),
    frame,
  )
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

/// Every Android key name this build has seen a device declare.
///
/// **Not invented and not remembered**: pulled from the emulator's own
/// `/system/usr/keylayout/*.kl` files, which map Linux scancodes to Android key
/// names, with
///
/// ```text
/// adb shell cat /system/usr/keylayout/<each>.kl | awk '$1=="key"{print $3}'
/// ```
///
/// on `sdk_gphone64_arm64` running Android 36. It exists because
/// `input keyevent BOGUS_KEY` **exits 0 and does nothing**, so an unrecognised
/// name has to be caught here or not at all.
///
/// It is a recognition aid, not an allowlist: `KeyEvent` defines names no
/// keylayout mentions, so an unlisted-but-well-formed name is still sent, with
/// [`KeyPress::recognised`] false so the UI can say the device may ignore it.
/// Sorted, and [`is_known_key`] binary-searches it.
pub const KNOWN_KEY_NAMES: &[&str] = &[
  "0",
  "1",
  "2",
  "3",
  "4",
  "5",
  "6",
  "7",
  "8",
  "9",
  "A",
  "ALT_LEFT",
  "ALT_RIGHT",
  "APOSTROPHE",
  "APP_SWITCH",
  "ASSIST",
  "B",
  "BACK",
  "BACKSLASH",
  "BOOKMARK",
  "BREAK",
  "BRIGHTNESS_DOWN",
  "BRIGHTNESS_UP",
  "BUTTON_1",
  "BUTTON_10",
  "BUTTON_11",
  "BUTTON_12",
  "BUTTON_13",
  "BUTTON_14",
  "BUTTON_15",
  "BUTTON_16",
  "BUTTON_2",
  "BUTTON_3",
  "BUTTON_4",
  "BUTTON_5",
  "BUTTON_6",
  "BUTTON_7",
  "BUTTON_8",
  "BUTTON_9",
  "BUTTON_A",
  "BUTTON_B",
  "BUTTON_C",
  "BUTTON_L1",
  "BUTTON_L2",
  "BUTTON_MODE",
  "BUTTON_R1",
  "BUTTON_R2",
  "BUTTON_SELECT",
  "BUTTON_START",
  "BUTTON_THUMBL",
  "BUTTON_THUMBR",
  "BUTTON_X",
  "BUTTON_Y",
  "BUTTON_Z",
  "C",
  "CALCULATOR",
  "CALENDAR",
  "CALL",
  "CAMERA",
  "CAPS_LOCK",
  "CAPTIONS",
  "CHANNEL_DOWN",
  "CHANNEL_UP",
  "CLOSE",
  "COMMA",
  "CONTACTS",
  "COPY",
  "CTRL_LEFT",
  "CTRL_RIGHT",
  "CUT",
  "D",
  "DEL",
  "DICTATE",
  "DPAD_CENTER",
  "DPAD_DOWN",
  "DPAD_LEFT",
  "DPAD_RIGHT",
  "DPAD_UP",
  "DVR",
  "E",
  "EISU",
  "EMOJI_PICKER",
  "ENTER",
  "ENVELOPE",
  "EQUALS",
  "ESCAPE",
  "EXPLORER",
  "F",
  "F1",
  "F10",
  "F11",
  "F12",
  "F13",
  "F14",
  "F15",
  "F16",
  "F17",
  "F18",
  "F19",
  "F2",
  "F20",
  "F21",
  "F22",
  "F23",
  "F24",
  "F3",
  "F4",
  "F5",
  "F6",
  "F7",
  "F8",
  "F9",
  "FOCUS",
  "FORWARD",
  "FORWARD_DEL",
  "FULLSCREEN",
  "FUNCTION",
  "G",
  "GRAVE",
  "GUIDE",
  "H",
  "HEADSETHOOK",
  "HENKAN",
  "HOME",
  "I",
  "INSERT",
  "J",
  "K",
  "KANA",
  "KATAKANA_HIRAGANA",
  "KEYBOARD_BACKLIGHT_DOWN",
  "KEYBOARD_BACKLIGHT_TOGGLE",
  "KEYBOARD_BACKLIGHT_UP",
  "L",
  "LANGUAGE_SWITCH",
  "LAST_CHANNEL",
  "LEFT_BRACKET",
  "LOCK",
  "M",
  "MACRO_1",
  "MACRO_2",
  "MACRO_3",
  "MACRO_4",
  "MEDIA_CLOSE",
  "MEDIA_EJECT",
  "MEDIA_FAST_FORWARD",
  "MEDIA_NEXT",
  "MEDIA_PAUSE",
  "MEDIA_PLAY",
  "MEDIA_PLAY_PAUSE",
  "MEDIA_PREVIOUS",
  "MEDIA_RECORD",
  "MEDIA_REWIND",
  "MEDIA_STOP",
  "MENU",
  "META_LEFT",
  "META_RIGHT",
  "MINUS",
  "MOVE_END",
  "MOVE_HOME",
  "MUHENKAN",
  "MUSIC",
  "MUTE",
  "N",
  "NEW",
  "NOTIFICATION",
  "NUMPAD_0",
  "NUMPAD_1",
  "NUMPAD_2",
  "NUMPAD_3",
  "NUMPAD_4",
  "NUMPAD_5",
  "NUMPAD_6",
  "NUMPAD_7",
  "NUMPAD_8",
  "NUMPAD_9",
  "NUMPAD_ADD",
  "NUMPAD_COMMA",
  "NUMPAD_DIVIDE",
  "NUMPAD_DOT",
  "NUMPAD_ENTER",
  "NUMPAD_EQUALS",
  "NUMPAD_LEFT_PAREN",
  "NUMPAD_MULTIPLY",
  "NUMPAD_RIGHT_PAREN",
  "NUMPAD_SUBTRACT",
  "NUM_LOCK",
  "O",
  "P",
  "PAGE_DOWN",
  "PAGE_UP",
  "PASTE",
  "PERIOD",
  "POUND",
  "POWER",
  "PRINT",
  "PROG_BLUE",
  "PROG_GREEN",
  "PROG_RED",
  "PROG_YELLOW",
  "Q",
  "R",
  "RECENT_APPS",
  "REFRESH",
  "RIGHT_BRACKET",
  "RO",
  "S",
  "SCROLL_LOCK",
  "SEARCH",
  "SEMICOLON",
  "SHIFT_LEFT",
  "SHIFT_RIGHT",
  "SLASH",
  "SLEEP",
  "SPACE",
  "STAR",
  "STYLUS_BUTTON_PRIMARY",
  "STYLUS_BUTTON_SECONDARY",
  "STYLUS_BUTTON_TAIL",
  "STYLUS_BUTTON_TERTIARY",
  "SYSRQ",
  "T",
  "TAB",
  "TV",
  "U",
  "V",
  "VOICE_ASSIST",
  "VOLUME_DOWN",
  "VOLUME_MUTE",
  "VOLUME_UP",
  "W",
  "WAKEUP",
  "X",
  "Y",
  "YEN",
  "Z",
  "ZENKAKU_HANKAKU",
  "ZOOM_IN",
  "ZOOM_OUT",
];

/// True for a key name a device on this machine has declared.
pub fn is_known_key(bare_name: &str) -> bool {
  KNOWN_KEY_NAMES.binary_search(&bare_name).is_ok()
}

/// A key to press, as `input keyevent` will receive it.
///
/// Verified that both spellings work: `input keyevent HOME` and
/// `input keyevent KEYCODE_HOME` each moved focus from Settings to the
/// launcher. The bare form is stored, because that is what
/// [`KNOWN_KEY_NAMES`] holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyPress {
  /// What is sent to the device: `HOME`, or `26` for a numeric keycode.
  pub key: String,
  /// False when the name is well formed but no key layout on this machine
  /// declares it. It is still sent — `KeyEvent` knows names no layout maps —
  /// but the device will ignore an unknown one **silently**, so the UI has to
  /// be able to say so.
  pub recognised: bool,
}

/// Parse a keycode from the UI.
///
/// Accepts `HOME`, `KEYCODE_HOME` and a plain number. Everything else is
/// refused here, because the device will not: `input keyevent BOGUS_KEY`
/// exits 0 and does nothing at all.
pub fn parse_key(raw: &str) -> Result<KeyPress, StreamError> {
  let trimmed = raw.trim();
  if trimmed.is_empty() {
    return Err(StreamError::rejected("No key was given."));
  }
  if trimmed.len() > 64 {
    return Err(StreamError::rejected(
      "That key name is far too long to be a keycode.",
    ));
  }
  if trimmed.chars().all(|c| c.is_ascii_digit()) {
    // A numeric keycode is whatever the framework maps it to; there is no name
    // to check it against, so it counts as recognised.
    return Ok(KeyPress {
      key: trimmed.to_string(),
      recognised: true,
    });
  }
  let upper = trimmed.to_ascii_uppercase();
  let bare = upper.strip_prefix("KEYCODE_").unwrap_or(&upper);
  if bare.is_empty()
    || !bare
      .chars()
      .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
  {
    return Err(StreamError::rejected(format!(
      "{trimmed:?} is not a keycode. Use a name like HOME or KEYCODE_VOLUME_UP, or a number."
    )));
  }
  Ok(KeyPress {
    key: bare.to_string(),
    recognised: is_known_key(bare),
  })
}

// ---------------------------------------------------------------------------
// Text
// ---------------------------------------------------------------------------

/// Escape text for the console's `event text`.
///
/// The console reads `\n`, `\xNN`, `\uNNNN` and `\\` as **literal escape
/// sequences inside the argument**, and `console::verb` refuses a real control
/// character because it would end the command line. So a backslash is doubled
/// and a real newline becomes the two characters `\` and `n`, which the console
/// turns back into a newline on the device.
///
/// A literal space needs no escaping: `emu event text 'x y'` typed `x y`.
/// The most escaped bytes one `event text` line carries. Well below the
/// console's line limit, so a long paste goes as several lines.
pub const CONSOLE_TEXT_CHUNK: usize = 1024;

/// Cut `text` into pieces whose escaped form is at most `limit` bytes. Cuts
/// fall between characters, so no escape is split. Pure.
pub fn console_text_chunks(text: &str, limit: usize) -> Vec<&str> {
  let mut chunks = Vec::new();
  let mut start = 0;
  let mut size = 0;
  for (index, c) in text.char_indices() {
    let width = console_text_escape(c.encode_utf8(&mut [0; 4])).len();
    if size + width > limit && index > start {
      chunks.push(&text[start..index]);
      start = index;
      size = 0;
    }
    size += width;
  }
  if start < text.len() {
    chunks.push(&text[start..]);
  }
  chunks
}

pub fn console_text_escape(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  for c in text.chars() {
    match c {
      '\\' => out.push_str("\\\\"),
      '\n' => out.push_str("\\n"),
      '\r' => out.push_str("\\r"),
      '\t' => out.push_str("\\t"),
      other if other.is_control() => {
        // Any other control character would end or corrupt the command line;
        // the console's own \xNN form carries it safely.
        out.push_str(&format!("\\x{:02X}", other as u32));
      }
      other => out.push(other),
    }
  }
  out
}

/// One `input` command line for each piece of `text`, joined into one shell
/// line, so a whole buffer costs one adb process.
///
/// `input text` turns `%s` into a space (measured on Android 36: `input text
/// 'a%sb'` typed `a b`), so the text is cut between every `%` and the `s`
/// after it: `input text 'a%'; input text 'sb'` types `a%sb`. A line break is
/// `input keyevent ENTER` and a tab is `input keyevent TAB`.
///
/// `input text` types only what the device's virtual key map holds, which is
/// printable ASCII. Measured on API 34: `input text 'é'` fails with a
/// `NullPointerException` in `InputShellCommand.sendText`. Such text is
/// refused here with the way out: a hardware keyboard lets the console type it.
pub fn adb_text_script(text: &str) -> Result<String, StreamError> {
  if let Some(bad) = text
    .chars()
    .find(|c| !(c.is_ascii_graphic() || matches!(c, ' ' | '\n' | '\r' | '\t')))
  {
    return Err(StreamError::rejected(format!(
      "{bad:?} cannot be typed on a device with no hardware keyboard: adb types plain ASCII only. \
       Turn on the hardware keyboard in the device settings and restart it to type this text."
    )));
  }
  let mut commands: Vec<String> = Vec::new();
  let mut piece = String::new();
  let flush = |piece: &mut String, commands: &mut Vec<String>| {
    if !piece.is_empty() {
      commands.push(format!("input text {}", shell::quote_arg(piece)));
      piece.clear();
    }
  };
  let mut chars = text.chars().peekable();
  while let Some(c) = chars.next() {
    match c {
      '\n' | '\r' => {
        flush(&mut piece, &mut commands);
        // A CRLF pair is one line break.
        if c == '\r' && chars.peek() == Some(&'\n') {
          chars.next();
        }
        commands.push("input keyevent ENTER".to_string());
      }
      '\t' => {
        flush(&mut piece, &mut commands);
        commands.push("input keyevent TAB".to_string());
      }
      '%' if chars.peek() == Some(&'s') => {
        piece.push('%');
        flush(&mut piece, &mut commands);
      }
      other => piece.push(other),
    }
  }
  flush(&mut piece, &mut commands);
  Ok(commands.join("; "))
}

/// Reject text no path can carry.
pub fn check_text(text: &str) -> Result<(), StreamError> {
  if text.is_empty() {
    return Err(StreamError::rejected("There is no text to type."));
  }
  if text.len() > MAX_TEXT_LEN {
    return Err(StreamError::rejected(format!(
      "That text is {} bytes; {MAX_TEXT_LEN} is the most that can be typed in one go.",
      text.len()
    )));
  }
  Ok(())
}

// ---------------------------------------------------------------------------
// The `input` command lines
// ---------------------------------------------------------------------------

/// `input tap <x> <y>`.
pub fn tap_argv(point: DevicePoint) -> Vec<String> {
  vec![
    "input".to_string(),
    "tap".to_string(),
    point.x.to_string(),
    point.y.to_string(),
  ]
}

/// `input swipe <x1> <y1> <x2> <y2> [duration]`.
///
/// The duration is always sent. Verified that it is optional
/// (`input swipe 540 1800 540 600` exits 0) but omitting it takes the
/// framework default, and a tile UI wants the gesture it asked for.
pub fn swipe_argv(from: DevicePoint, to: DevicePoint, duration_ms: u64) -> Vec<String> {
  vec![
    "input".to_string(),
    "swipe".to_string(),
    from.x.to_string(),
    from.y.to_string(),
    to.x.to_string(),
    to.y.to_string(),
    clamp_duration(duration_ms).to_string(),
  ]
}

/// A long press, as a zero-distance swipe.
///
/// `input tap` has no hold; the standard way to hold a finger down through adb
/// is a swipe that does not move. Straight from `input`'s own usage:
/// `swipe <x1> <y1> <x2> <y2> [duration(ms)]`.
pub fn long_press_argv(point: DevicePoint, hold_ms: u64) -> Vec<String> {
  swipe_argv(point, point, hold_ms.max(1))
}

/// `input keyevent [--longpress] <key> [<key> …]`.
///
/// `--longpress` is from `input`'s own usage text on this device:
/// `keyevent [--longpress|--duration <duration to hold key down in ms>] …`.
/// The key is named `times` times (at least one, at most
/// [`MAX_KEY_REPEAT`]), which `input` presses in order.
pub fn key_argv(key: &KeyPress, long_press: bool, times: u32) -> Vec<String> {
  let mut argv = vec!["input".to_string(), "keyevent".to_string()];
  if long_press {
    argv.push("--longpress".to_string());
  }
  for _ in 0..times.clamp(1, MAX_KEY_REPEAT) {
    argv.push(key.key.clone());
  }
  argv
}

fn clamp_duration(duration_ms: u64) -> u64 {
  duration_ms.clamp(1, MAX_SWIPE_MS)
}

// ---------------------------------------------------------------------------
// Reading `input`'s complaints
// ---------------------------------------------------------------------------

/// Turn whatever `input` printed into one sentence worth showing.
///
/// A failed `input` prints a Java stack trace; the useful part is the exception
/// line and nothing else. Captured verbatim from this device:
///
/// ```text
/// $ adb shell "input tap abc def"      (exit 255)
/// stderr:
///   Exception occurred while executing 'tap':
///   java.lang.IllegalArgumentException: Error: Invalid arguments for command: tap
///           at com.android.server.input.InputShellCommand.onCommand(InputShellCommand.java:313)
///           …
/// $ adb shell "input bogusverb"        (exit 0!)
/// stdout: Unknown command: bogusverb
/// ```
///
/// `None` when nothing looks like a complaint, which is the normal case.
pub fn summarise_input_failure(stdout: &str, stderr: &str) -> Option<String> {
  let mut fallback: Option<String> = None;
  for line in stdout.lines().chain(stderr.lines()) {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with("at ") {
      continue;
    }
    if trimmed.starts_with("Exception occurred while executing") {
      // A header, not the reason. The next line carries it.
      continue;
    }
    if let Some(message) = java_exception_message(trimmed) {
      return Some(message);
    }
    if trimmed.starts_with("Unknown command") {
      return Some(trimmed.to_string());
    }
    if fallback.is_none() {
      fallback = Some(trimmed.to_string());
    }
  }
  fallback
}

/// The message half of a `some.package.SomeException: message` line.
fn java_exception_message(line: &str) -> Option<String> {
  let (class, message) = line.split_once(": ")?;
  if class.contains(char::is_whitespace) {
    return None;
  }
  if !(class.ends_with("Exception") || class.ends_with("Error")) {
    return None;
  }
  // `input` wraps its own complaints as `Error: <reason>`; one prefix is enough.
  let message = message.strip_prefix("Error: ").unwrap_or(message);
  let message = message.trim();
  if message.is_empty() {
    None
  } else {
    Some(message.to_string())
  }
}

/// Points along a straight swipe, for the console fallback.
///
/// Endpoints included, so a `steps` of 12 produces 13 points. Pure so the
/// interpolation can be checked without a device.
pub fn interpolate(
  from: DevicePoint,
  to: DevicePoint,
  steps: u32,
  frame: Geometry,
) -> Vec<DevicePoint> {
  let steps = steps.max(1);
  let mut points = Vec::with_capacity(steps as usize + 1);
  for step in 0..=steps {
    let t = f64::from(step) / f64::from(steps);
    let x = f64::from(from.x) + (f64::from(to.x) - f64::from(from.x)) * t;
    let y = f64::from(from.y) + (f64::from(to.y) - f64::from(from.y)) * t;
    // Round rather than floor here: these are samples along a line, not a hit
    // test, and flooring would bias the whole gesture up and left.
    points.push(clamp_to_frame(x.round(), y.round(), frame));
  }
  points
}

// ---------------------------------------------------------------------------
// Injection
// ---------------------------------------------------------------------------

/// What one injection did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Injected {
  pub device_id: String,
  /// Which path carried it.
  pub path: InputPath,
  /// True when the preferred path failed and the other one was used.
  pub fell_back: bool,
  /// Something the user should know: an unrecognised key name, a swipe
  /// synthesised without velocity control. `None` when there is nothing to say.
  pub note: Option<String>,
}

/// Where a console coordinate goes: the screen the point is on, and the
/// display rotation that turns it into a touch-panel point.
///
/// `rotation` is `None` when it could not be read. Then every gesture with
/// coordinates takes the adb path, which works in screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
  pub screen: Geometry,
  pub rotation: Option<Rotation>,
}

impl Placement {
  fn panel(self, point: DevicePoint) -> Option<DevicePoint> {
    self
      .rotation
      .map(|rotation| to_panel(point, self.screen, rotation))
  }
}

/// One step of a live pointer gesture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PointerPhase {
  Down,
  Move,
  Up,
  Cancel,
}

impl PointerPhase {
  /// The console's button state: held for down and move, released after.
  fn button(self) -> u32 {
    u32::from(matches!(self, Self::Down | Self::Move))
  }

  /// The word `input motionevent` takes.
  fn motion_word(self) -> &'static str {
    match self {
      Self::Down => "DOWN",
      Self::Move => "MOVE",
      Self::Up => "UP",
      Self::Cancel => "CANCEL",
    }
  }
}

/// Steps in a wheel scroll, and how long the finger rests before it lifts.
/// The rest is what stops a fling: Android measures the release velocity over
/// the last movement, and a still finger has none.
const SCROLL_STEPS: u32 = 5;
const SCROLL_GAP: Duration = Duration::from_millis(8);
const SCROLL_REST: Duration = Duration::from_millis(80);

/// The most key presses one `input keyevent` line carries for a held key.
pub const MAX_KEY_REPEAT: u32 = 32;

/// Sends input to one device over whichever path suits the operation.
///
/// Gestures with coordinates go through the emulator's gRPC service first
/// ([`touch`]) when it has one, then the console, then adb. The gRPC
/// connection is made on first use and kept ([`Link`]).
///
/// Order between calls is the job of [`super::driver::Driver`], which owns one
/// of these for each running device. The console connection is pooled by
/// [`crate::console::pool`], so the TCP handshake is not paid again.
#[derive(Debug)]
pub struct Injector {
  device_id: String,
  adb: Adb,
  serial: Serial,
  console: ConsoleTarget,
  /// True when the AVD has a hardware keyboard. Without one, the console's
  /// `event text` answers `OK` and types nothing (measured on API 34 with
  /// `hw.keyboard=no`; with `hw.keyboard=yes` the same command typed
  /// `helloX é`).
  keyboard: bool,
  link: Link,
}

impl Injector {
  pub fn new(
    device_id: String,
    adb: Adb,
    serial: Serial,
    console: ConsoleTarget,
    keyboard: bool,
    link: Link,
  ) -> Self {
    Self {
      device_id,
      adb,
      serial,
      console,
      keyboard,
      link,
    }
  }

  /// The way to the emulator's gRPC service.
  pub fn link(&self) -> &Link {
    &self.link
  }

  /// Drop a gRPC connection that failed, and say why for the fallback note.
  async fn forget_grpc(&self, error: GrpcError) -> String {
    self.link.reset().await;
    error.to_string()
  }

  pub fn device_id(&self) -> &str {
    &self.device_id
  }

  pub fn adb(&self) -> &Adb {
    &self.adb
  }

  pub fn serial(&self) -> &Serial {
    &self.serial
  }

  /// A tap, held for `hold_ms` before release.
  ///
  /// Console first: `event mouse <x> <y> 0 1` then `… 0 0` is two writes on an
  /// already-open socket, against a process spawn plus a device shell for adb.
  /// `0` is the touch screen, verbatim from the console's own help: `Where
  /// device: 0 = touch screen, 1 = trackball`.
  pub async fn tap(
    &self,
    point: DevicePoint,
    hold_ms: u64,
    placement: Placement,
  ) -> Result<Injected, StreamError> {
    let hold = hold_ms.min(MAX_HOLD_MS);
    macros::note(&self.device_id, || macros::Input::Tap {
      at: normalize(point, placement.screen),
      hold_ms: hold,
    });
    let argv = if hold >= 1 {
      long_press_argv(point, hold)
    } else {
      tap_argv(point)
    };
    let Some(panel) = placement.panel(point) else {
      self.run_input(&argv, "input tap").await?;
      return Ok(self.done(InputPath::Adb, false, None));
    };
    let mut grpc_failed = None;
    if let Some(controller) = self.link.controller().await {
      match touch::tap(&controller, panel, Duration::from_millis(hold)).await {
        Ok(()) => return Ok(self.done(InputPath::Grpc, false, None)),
        Err(error) => grpc_failed = Some(self.forget_grpc(error).await),
      }
    }
    match self.console_tap(panel, hold).await {
      Ok(()) => Ok(self.done(
        InputPath::Console,
        grpc_failed.is_some(),
        grpc_failed.as_deref().map(fallback_note),
      )),
      Err(console_error) => {
        self.run_input(&argv, "input tap").await?;
        Ok(self.done(
          InputPath::Adb,
          true,
          Some(fallback_note(&console_error.message)),
        ))
      }
    }
  }

  /// A swipe from one point to another over `duration_ms`.
  ///
  /// **adb first here, unlike a tap.** The console has no swipe verb at all, so
  /// its version has to be synthesised from `CONSOLE_SWIPE_STEPS` separate
  /// `event mouse` round trips whose spacing in time is whatever the network
  /// and the emulator give it — the gesture arrives, but its velocity is not
  /// the one that was asked for, and velocity is what a fling depends on.
  /// `input swipe x1 y1 x2 y2 <ms>` takes the duration as an argument.
  pub async fn swipe(
    &self,
    from: DevicePoint,
    to: DevicePoint,
    duration_ms: u64,
    placement: Placement,
  ) -> Result<Injected, StreamError> {
    macros::note(&self.device_id, || macros::Input::Swipe {
      from: normalize(from, placement.screen),
      to: normalize(to, placement.screen),
      duration_ms,
    });
    if let Some(done) = self.grpc_swipe(from, to, duration_ms, placement).await {
      return Ok(done);
    }
    let argv = swipe_argv(from, to, duration_ms);
    match self.run_input(&argv, "input swipe").await {
      Ok(_) => Ok(self.done(InputPath::Adb, false, None)),
      Err(adb_error) => {
        let gap = Duration::from_millis(
          clamp_duration(duration_ms) / u64::from(CONSOLE_SWIPE_STEPS.max(1)),
        );
        self
          .console_drag(
            from,
            to,
            CONSOLE_SWIPE_STEPS,
            gap,
            Duration::ZERO,
            placement,
          )
          .await
          .map_err(|_| adb_error.clone())?;
        Ok(self.done(
          InputPath::Console,
          true,
          Some(format!(
            "{} The swipe was rebuilt from {CONSOLE_SWIPE_STEPS} console pointer moves, so its \
             speed is approximate.",
            fallback_note(&adb_error.to_string())
          )),
        ))
      }
    }
  }

  /// A swipe through gRPC, a point each [`touch::SWIPE_STEP`]. `None` when
  /// the device has no gRPC service or the call failed.
  async fn grpc_swipe(
    &self,
    from: DevicePoint,
    to: DevicePoint,
    duration_ms: u64,
    placement: Placement,
  ) -> Option<Injected> {
    let duration = Duration::from_millis(clamp_duration(duration_ms));
    let steps = touch::swipe_steps(duration);
    let panels: Vec<DevicePoint> = interpolate(from, to, steps, placement.screen)
      .into_iter()
      .map(|point| placement.panel(point))
      .collect::<Option<_>>()?;
    let controller = self.link.controller().await?;
    match touch::drag(&controller, &panels, duration / steps, Duration::ZERO).await {
      Ok(()) => Some(self.done(InputPath::Grpc, false, None)),
      Err(error) => {
        log::warn!("{}", self.forget_grpc(error).await);
        None
      }
    }
  }

  /// One step of a live gesture: the finger goes down, moves, or lifts.
  ///
  /// gRPC and the console send each step as it happens, so a drag and a long
  /// press reach the device while the pointer moves, not after release.
  /// Without either, `input motionevent` carries the same step at the cost of
  /// a process for each.
  ///
  /// `finger` names one finger of a multi-touch gesture. Only gRPC has more
  /// than one, so a finger other than 0 needs it.
  pub async fn pointer(
    &self,
    phase: PointerPhase,
    point: DevicePoint,
    placement: Placement,
    finger: u32,
  ) -> Result<Injected, StreamError> {
    macros::note(&self.device_id, || macros::Input::Pointer {
      phase,
      at: normalize(point, placement.screen),
      finger,
    });
    let panel = placement.panel(point);
    let mut grpc_failed = None;
    if let Some(panel) = panel
      && let Some(controller) = self.link.controller().await
    {
      match touch::pointer(&controller, phase, panel, finger).await {
        Ok(()) => return Ok(self.done(InputPath::Grpc, false, None)),
        Err(error) => grpc_failed = Some(self.forget_grpc(error).await),
      }
    }
    if finger != 0 {
      return Err(StreamError::rejected(match grpc_failed {
        Some(reason) => format!("A second finger needs the emulator's gRPC service: {reason}"),
        None => {
          "A second finger needs the emulator's gRPC service, which this device does not have."
            .to_string()
        }
      }));
    }
    let argv = vec![
      "input".to_string(),
      "motionevent".to_string(),
      phase.motion_word().to_string(),
      point.x.to_string(),
      point.y.to_string(),
    ];
    let Some(panel) = panel else {
      self.run_input(&argv, "input motionevent").await?;
      return Ok(self.done(InputPath::Adb, false, None));
    };
    match pool()
      .execute(&self.console, &mouse_verb(panel, phase.button()))
      .await
    {
      Ok(_) => Ok(self.done(
        InputPath::Console,
        grpc_failed.is_some(),
        grpc_failed.as_deref().map(fallback_note),
      )),
      Err(console_error) => {
        self.run_input(&argv, "input motionevent").await?;
        Ok(self.done(
          InputPath::Adb,
          true,
          Some(fallback_note(&console_error.message)),
        ))
      }
    }
  }

  /// A wheel scroll: the finger goes down at `from`, moves to `to`, rests, and
  /// lifts, so the content moves by the distance and does not fling.
  pub async fn scroll(
    &self,
    from: DevicePoint,
    to: DevicePoint,
    placement: Placement,
  ) -> Result<Injected, StreamError> {
    macros::note(&self.device_id, || macros::Input::Scroll {
      from: normalize(from, placement.screen),
      to: normalize(to, placement.screen),
    });
    let panels: Option<Vec<DevicePoint>> = interpolate(from, to, SCROLL_STEPS, placement.screen)
      .into_iter()
      .map(|point| placement.panel(point))
      .collect();
    if let Some(panels) = panels
      && let Some(controller) = self.link.controller().await
    {
      match touch::drag(&controller, &panels, SCROLL_GAP, SCROLL_REST).await {
        Ok(()) => return Ok(self.done(InputPath::Grpc, false, None)),
        Err(error) => log::warn!("{}", self.forget_grpc(error).await),
      }
    }
    match self
      .console_drag(from, to, SCROLL_STEPS, SCROLL_GAP, SCROLL_REST, placement)
      .await
    {
      Ok(()) => Ok(self.done(InputPath::Console, false, None)),
      Err(console_error) => {
        // A slow swipe moves the content with little fling.
        self
          .run_input(&swipe_argv(from, to, 400), "input swipe")
          .await?;
        Ok(self.done(
          InputPath::Adb,
          true,
          Some(fallback_note(&console_error.to_string())),
        ))
      }
    }
  }

  /// A key press, `times` times.
  ///
  /// gRPC `sendKey` on an AVD with a keyboard, for the keys it names
  /// ([`touch::key_name`]). Else adb: the console's `event send` takes Linux
  /// input codes, and measured on API 34 with a hardware keyboard, `event send
  /// EV_KEY:KEY_BACKSPACE:1 EV_KEY:KEY_BACKSPACE:0` answered `OK` and deleted
  /// nothing. A held key sends its repeats as one `input keyevent K K K`, so
  /// key repeat does not start a process for each repeat. A long press uses
  /// adb's `--longpress`.
  pub async fn key(
    &self,
    key: &KeyPress,
    long_press: bool,
    times: u32,
  ) -> Result<Injected, StreamError> {
    macros::note(&self.device_id, || macros::Input::Key {
      key: key.key.clone(),
      long_press,
      times,
    });
    if !long_press
      && self.keyboard
      && let Some(name) = touch::key_name(&key.key)
      && let Some(controller) = self.link.controller().await
    {
      match touch::press(&controller, name, times.clamp(1, MAX_KEY_REPEAT)).await {
        Ok(()) => return Ok(self.done(InputPath::Grpc, false, None)),
        Err(error) => log::warn!("{}", self.forget_grpc(error).await),
      }
    }
    let argv = key_argv(key, long_press, times);
    self.run_input(&argv, "input keyevent").await?;
    let note = if key.recognised {
      None
    } else {
      Some(format!(
        "No key layout on this machine declares {}, and the device ignores an unknown key without \
         saying so, so nothing may have happened.",
        key.key
      ))
    };
    Ok(self.done(InputPath::Adb, false, note))
  }

  /// Type text.
  ///
  /// With a hardware keyboard the console's `event text` is first: it is one
  /// pooled write and types any character. Without one, or when the console
  /// fails, adb types it ([`adb_text_script`]).
  pub async fn text(&self, text: &str) -> Result<Injected, StreamError> {
    check_text(text)?;
    macros::note(&self.device_id, || macros::Input::Text {
      text: text.to_string(),
    });
    if !self.keyboard {
      self.adb_text(text).await?;
      return Ok(self.done(InputPath::Adb, false, None));
    }
    let chunks = console_text_chunks(text, CONSOLE_TEXT_CHUNK);
    for (sent, chunk) in chunks.iter().enumerate() {
      let verb = Verb::EventText {
        message: console_text_escape(chunk),
      };
      if let Err(console_error) = pool().execute(&self.console, &verb).await {
        self.adb_text(&chunks[sent..].concat()).await?;
        return Ok(self.done(
          InputPath::Adb,
          true,
          Some(fallback_note(&console_error.message)),
        ));
      }
    }
    Ok(self.done(InputPath::Console, false, None))
  }

  async fn adb_text(&self, text: &str) -> Result<Captured, StreamError> {
    let script = adb_text_script(text)?;
    self
      .run_checked(&[script], Quoting::Raw, "input text")
      .await
  }

  async fn console_tap(
    &self,
    panel: DevicePoint,
    hold_ms: u64,
  ) -> Result<(), crate::console::ConsoleError> {
    pool().execute(&self.console, &mouse_verb(panel, 1)).await?;
    if hold_ms > 0 {
      tokio::time::sleep(Duration::from_millis(hold_ms)).await;
    }
    pool().execute(&self.console, &mouse_verb(panel, 0)).await?;
    Ok(())
  }

  /// A drag built from console pointer moves, in screen coordinates.
  async fn console_drag(
    &self,
    from: DevicePoint,
    to: DevicePoint,
    steps: u32,
    gap: Duration,
    rest: Duration,
    placement: Placement,
  ) -> Result<(), StreamError> {
    let points = interpolate(from, to, steps, placement.screen);
    let panels: Vec<DevicePoint> = points
      .iter()
      .map(|point| placement.panel(*point))
      .collect::<Option<_>>()
      .ok_or_else(|| {
        StreamError::device(
          &self.device_id,
          "event mouse",
          "the display rotation is not known, so a console point cannot be placed",
        )
      })?;
    for (index, panel) in panels.iter().enumerate() {
      self.console_mouse(*panel, 1).await?;
      if index + 1 < panels.len() && !gap.is_zero() {
        tokio::time::sleep(gap).await;
      }
    }
    if !rest.is_zero() {
      tokio::time::sleep(rest).await;
    }
    match panels.last() {
      Some(last) => self.console_mouse(*last, 0).await,
      None => Ok(()),
    }
  }

  async fn console_mouse(&self, panel: DevicePoint, button: u32) -> Result<(), StreamError> {
    pool()
      .execute(&self.console, &mouse_verb(panel, button))
      .await
      .map(|_| ())
      .map_err(|e| from_console(&self.device_id, "event mouse", e))
  }

  /// Run one `input …` line and turn a silent-but-wrong answer into an error.
  async fn run_input(&self, argv: &[String], attempted: &str) -> Result<Captured, StreamError> {
    self.run_checked(argv, Quoting::Quoted, attempted).await
  }

  /// `input`'s exit code cannot be trusted on its own — `input bogusverb`
  /// exits 0 with `Unknown command: bogusverb` on stdout — so both the status
  /// and the output are checked.
  async fn run_checked(
    &self,
    argv: &[String],
    quoting: Quoting,
    attempted: &str,
  ) -> Result<Captured, StreamError> {
    let captured = shell::run(&self.adb, &self.serial, argv, quoting, SHELL_TIMEOUT)
      .await
      .map_err(|e| from_adb(&self.device_id, attempted, e))?;

    let stdout = captured.stdout_text();
    let stderr = captured.stderr_text();
    if let Some(problem) = summarise_input_failure(&stdout, &stderr) {
      return Err(StreamError::device(&self.device_id, attempted, problem));
    }
    if !captured.success() {
      return Err(StreamError::device(
        &self.device_id,
        attempted,
        format!(
          "the device shell exited {}",
          captured
            .code
            .map(|c| c.to_string())
            .unwrap_or_else(|| "on a signal".to_string())
        ),
      ));
    }
    Ok(captured)
  }

  fn done(&self, path: InputPath, fell_back: bool, note: Option<String>) -> Injected {
    Injected {
      device_id: self.device_id.clone(),
      path,
      fell_back,
      note,
    }
  }
}

fn mouse_verb(point: DevicePoint, button_state: u32) -> Verb {
  Verb::EventMouse {
    // The console takes signed coordinates; ours are already clamped into the
    // frame, so the conversion cannot be lossy for any real screen.
    x: i32::try_from(point.x).unwrap_or(i32::MAX),
    y: i32::try_from(point.y).unwrap_or(i32::MAX),
    device: PointerDevice::TouchScreen,
    button_state,
  }
}

fn fallback_note(reason: &str) -> String {
  format!("The preferred path was unavailable ({reason}), so the other one was used.")
}

#[cfg(test)]
mod tests {
  use super::*;

  const PIXEL: Geometry = Geometry {
    width: 1080,
    height: 2424,
  };

  /// A tile of a given size. `Tile` is a plain pair, so this is only here to
  /// keep the test bodies readable.
  fn tile(width: f64, height: f64) -> Tile {
    Tile { width, height }
  }

  fn map(tile: Tile, fit: Fit, x: f64, y: f64) -> Mapped {
    map_tile_point(tile, PIXEL, fit, x, y).expect("mappable")
  }

  // -- the transform ------------------------------------------------------

  /// A tile the same shape as the device has no bars, so the mapping is a
  /// plain scale.
  #[test]
  fn a_matching_aspect_tile_scales_straight_through() {
    let tile = tile(270.0, 606.0); // exactly a quarter of 1080x2424
    assert_eq!(
      map(tile, Fit::Contain, 0.0, 0.0).point,
      DevicePoint::new(0, 0)
    );
    assert_eq!(
      map(tile, Fit::Contain, 135.0, 303.0).point,
      DevicePoint::new(540, 1212)
    );
    // The very last addressable pixel, not one past it.
    let last = map(tile, Fit::Contain, 269.999, 605.999);
    assert_eq!(last.point, DevicePoint::new(1079, 2423));
    assert!(last.inside);
  }

  /// The off-by-one this whole module is built to avoid. `event mouse 1080
  /// 2424` lands on the touchscreen's maximum ABS value — one step past the
  /// screen — so the clamp target is 1079, never 1080.
  #[test]
  fn the_bottom_right_corner_clamps_to_the_last_pixel_not_the_size() {
    let tile = tile(270.0, 606.0);
    let corner = map(tile, Fit::Contain, 270.0, 606.0);
    assert_eq!(corner.point, DevicePoint::new(1079, 2423));
    assert!(
      !corner.inside,
      "the corner is one pixel outside the picture"
    );
  }

  /// A wide tile letterboxes with bars on the left and right; a click on a bar
  /// is not on the device.
  #[test]
  fn contain_puts_the_bars_on_the_long_axis_and_reports_a_miss() {
    // 400x606 tile, 1080x2424 frame: scale = min(400/1080, 606/2424) = 0.25,
    // drawn 270x606, so 65px bars on each side.
    let tile = tile(400.0, 606.0);
    let on_bar = map(tile, Fit::Contain, 10.0, 300.0);
    assert!(!on_bar.inside, "10px in is a letterbox bar");
    assert_eq!(on_bar.point.x, 0, "a miss still clamps onto the screen");

    let just_inside = map(tile, Fit::Contain, 65.0, 300.0);
    assert!(just_inside.inside);
    assert_eq!(just_inside.point.x, 0);

    let centre = map(tile, Fit::Contain, 200.0, 303.0);
    assert!(centre.inside);
    assert_eq!(centre.point, DevicePoint::new(540, 1212));

    let past_right = map(tile, Fit::Contain, 336.0, 300.0);
    assert!(!past_right.inside);
    assert_eq!(past_right.point.x, 1079);
  }

  /// A tall tile letterboxes the other way round.
  #[test]
  fn contain_puts_the_bars_on_the_short_axis_when_the_tile_is_tall() {
    // 270x800 tile: scale = min(0.25, 0.33) = 0.25, drawn 270x606, 97px bars.
    let tile = tile(270.0, 800.0);
    assert!(!map(tile, Fit::Contain, 135.0, 10.0).inside);
    assert_eq!(map(tile, Fit::Contain, 135.0, 10.0).point.y, 0);
    assert!(map(tile, Fit::Contain, 135.0, 400.0).inside);
    assert!(!map(tile, Fit::Contain, 135.0, 790.0).inside);
    assert_eq!(map(tile, Fit::Contain, 135.0, 790.0).point.y, 2423);
  }

  /// Cover crops instead of barring, so every point in the tile is on the
  /// device and nothing is ever a miss.
  #[test]
  fn cover_crops_so_every_tile_point_is_on_the_device() {
    // 400x606 tile: scale = max(400/1080, 606/2424) = 0.3704, drawn 400x898,
    // so 146px of the frame is cropped off the top and bottom.
    let tile = tile(400.0, 606.0);
    let top_left = map(tile, Fit::Cover, 0.0, 0.0);
    assert!(top_left.inside);
    assert_eq!(top_left.point.x, 0);
    assert!(
      top_left.point.y > 0,
      "cover hides the top of the frame, so y=0 in the tile is not y=0 on the device"
    );
    let centre = map(tile, Fit::Cover, 200.0, 303.0);
    assert_eq!(centre.point, DevicePoint::new(540, 1212));
  }

  /// Fill stretches, so the two axes scale independently.
  #[test]
  fn fill_stretches_each_axis_on_its_own() {
    let tile = tile(540.0, 606.0);
    assert_eq!(
      map(tile, Fit::Fill, 270.0, 303.0).point,
      DevicePoint::new(540, 1212)
    );
    // Half way across a 540-wide tile is half way across a 1080-wide frame
    // even though the aspect ratios differ wildly.
    assert_eq!(map(tile, Fit::Fill, 0.0, 0.0).point, DevicePoint::new(0, 0));
    assert!(map(tile, Fit::Fill, 539.0, 605.0).inside);
  }

  /// A landscape frame is the same code path; this is what a rotated device
  /// produces, and it is why the frame rather than `wm size` is the input.
  #[test]
  fn a_rotated_frame_maps_with_no_special_case() {
    let landscape = Geometry::new(2424, 1080);
    let tile = tile(606.0, 270.0);
    let mapped = map_tile_point(tile, landscape, Fit::Contain, 303.0, 135.0).expect("mappable");
    assert_eq!(mapped.point, DevicePoint::new(1212, 540));
    assert!(mapped.inside);
  }

  #[test]
  fn a_click_outside_the_tile_clamps_rather_than_wrapping() {
    let tile = tile(270.0, 606.0);
    let far_negative = map(tile, Fit::Contain, -5000.0, -5000.0);
    assert_eq!(far_negative.point, DevicePoint::new(0, 0));
    assert!(!far_negative.inside);
    let far_positive = map(tile, Fit::Contain, 5000.0, 5000.0);
    assert_eq!(far_positive.point, DevicePoint::new(1079, 2423));
    assert!(!far_positive.inside);
  }

  #[test]
  fn a_degenerate_tile_or_frame_is_refused_with_a_reason() {
    for (w, h) in [(0.0, 100.0), (100.0, 0.0), (-1.0, 10.0)] {
      let error = map_tile_point(tile(w, h), PIXEL, Fit::Contain, 1.0, 1.0).expect_err("no area");
      assert!(error.to_string().contains("no area"), "{error}");
    }
    let error =
      map_tile_point(tile(f64::NAN, 10.0), PIXEL, Fit::Contain, 1.0, 1.0).expect_err("nan tile");
    assert!(error.to_string().contains("not a number"), "{error}");
    let error = map_tile_point(
      tile(10.0, 10.0),
      Geometry::new(0, 10),
      Fit::Contain,
      1.0,
      1.0,
    )
    .expect_err("no frame");
    assert!(error.to_string().contains("no pixels"), "{error}");
    let error =
      map_tile_point(tile(10.0, 10.0), PIXEL, Fit::Contain, f64::NAN, 1.0).expect_err("nan click");
    assert!(error.to_string().contains("not numbers"), "{error}");
  }

  /// Every pixel column of a small tile must map somewhere sensible and
  /// monotonically, which is what stops a drag jittering backwards.
  #[test]
  fn the_mapping_is_monotonic_across_a_whole_tile() {
    let tile = tile(160.0, 360.0);
    let mut previous = 0;
    for step in 0..=160 {
      let mapped = map(tile, Fit::Contain, f64::from(step), 180.0);
      assert!(
        mapped.point.x >= previous,
        "x went backwards at tile x={step}"
      );
      previous = mapped.point.x;
    }
    assert_eq!(previous, 1079);
  }

  // -- normalisation ------------------------------------------------------

  /// The property the whole of sync scaling rests on: same resolution in, same
  /// pixel out, for every pixel.
  #[test]
  fn normalising_and_back_is_the_identity_on_one_resolution() {
    let frame = Geometry::new(1080, 2424);
    for x in [0u32, 1, 2, 539, 540, 1078, 1079] {
      for y in [0u32, 1, 1212, 2422, 2423] {
        let point = DevicePoint::new(x, y);
        assert_eq!(
          denormalize(normalize(point, frame), frame),
          point,
          "round trip changed ({x},{y})"
        );
      }
    }
  }

  #[test]
  fn normalising_scales_between_two_resolutions() {
    let big = Geometry::new(1080, 2424);
    let small = Geometry::new(540, 1212);
    // The centre stays the centre.
    let centre = denormalize(normalize(DevicePoint::new(540, 1212), big), small);
    assert_eq!(centre, DevicePoint::new(270, 606));
    // And the corners stay corners rather than falling off.
    assert_eq!(
      denormalize(normalize(DevicePoint::new(0, 0), big), small),
      DevicePoint::new(0, 0)
    );
    assert_eq!(
      denormalize(normalize(DevicePoint::new(1079, 2423), big), small),
      DevicePoint::new(539, 1211)
    );
  }

  #[test]
  fn normalising_an_empty_frame_is_the_origin_rather_than_a_division_by_zero() {
    assert_eq!(
      normalize(DevicePoint::new(5, 5), Geometry::new(0, 0)),
      (0.0, 0.0)
    );
    assert_eq!(
      denormalize((0.5, 0.5), Geometry::new(0, 0)),
      DevicePoint::new(0, 0)
    );
  }

  // -- keys ---------------------------------------------------------------

  #[test]
  fn both_spellings_of_a_key_name_are_accepted() {
    for raw in ["HOME", "KEYCODE_HOME", "home", "  keycode_home  "] {
      let key = parse_key(raw).expect(raw);
      assert_eq!(key.key, "HOME");
      assert!(key.recognised);
    }
  }

  #[test]
  fn a_numeric_keycode_is_passed_through() {
    let key = parse_key("26").expect("numeric");
    assert_eq!(key.key, "26");
    assert!(key.recognised);
  }

  /// The device silently ignores an unknown key name, so the flag has to come
  /// from here. It is a flag, not a refusal: `KeyEvent` names keys no layout
  /// declares.
  #[test]
  fn a_well_formed_but_undeclared_key_is_sent_with_a_warning_flag() {
    let key = parse_key("KEYCODE_SOMETHING_NEW").expect("well formed");
    assert_eq!(key.key, "SOMETHING_NEW");
    assert!(!key.recognised);
  }

  #[test]
  fn a_malformed_key_is_refused_with_an_example() {
    for raw in ["", "   ", "a b", "HOME;reboot", "HOME-KEY", "$(id)"] {
      let error = parse_key(raw).expect_err(raw);
      let message = error.to_string();
      assert!(!message.is_empty());
    }
    let message = parse_key("HOME KEY").expect_err("space").to_string();
    assert!(message.contains("KEYCODE_VOLUME_UP"), "{message}");
  }

  #[test]
  fn an_absurdly_long_key_name_is_refused() {
    let error = parse_key(&"A".repeat(65)).expect_err("too long");
    assert!(error.to_string().contains("too long"), "{error}");
  }

  /// The list came off the device's own key layouts, so these have to be in it.
  #[test]
  fn the_known_key_list_holds_the_keys_a_tile_ui_binds() {
    for name in [
      "HOME",
      "BACK",
      "APP_SWITCH",
      "POWER",
      "VOLUME_UP",
      "VOLUME_DOWN",
      "ENTER",
      "DEL",
      "TAB",
      "MENU",
      "SEARCH",
      "CAMERA",
      "DPAD_UP",
    ] {
      assert!(is_known_key(name), "{name} should be a declared key");
    }
    assert!(!is_known_key("BOGUS_KEY"));
  }

  /// `is_known_key` binary-searches, so an unsorted list would silently answer
  /// "no" for real keys.
  #[test]
  fn the_known_key_list_is_sorted_and_has_no_duplicates() {
    for pair in KNOWN_KEY_NAMES.windows(2) {
      assert!(
        pair[0] < pair[1],
        "{} then {} is out of order",
        pair[0],
        pair[1]
      );
    }
  }

  // -- text ---------------------------------------------------------------

  /// Measured: `input text 'a%sb'` types `a b`. Cutting between `%` and `s`
  /// types the text as written.
  #[test]
  fn adb_text_is_cut_where_input_would_rewrite_it() {
    assert_eq!(
      adb_text_script("a%sb").expect("ascii"),
      "input text a%; input text sb"
    );
    assert_eq!(
      adb_text_script("100%s").expect("ascii"),
      "input text 100%; input text s"
    );
    assert_eq!(
      adb_text_script("100% sure").expect("ascii"),
      "input text '100% sure'"
    );
  }

  #[test]
  fn line_breaks_and_tabs_become_keys() {
    assert_eq!(
      adb_text_script("one\ntwo").expect("ascii"),
      "input text one; input keyevent ENTER; input text two"
    );
    assert_eq!(
      adb_text_script("a\r\nb\tc").expect("ascii"),
      "input text a; input keyevent ENTER; input text b; input keyevent TAB; input text c"
    );
  }

  /// Measured on API 34: `input text 'é'` fails inside `sendText`. The text
  /// is refused before anything is sent, with the way out.
  #[test]
  fn text_adb_cannot_type_is_refused_with_the_way_out() {
    let error = adb_text_script("na\u{ef}ve").expect_err("not ascii");
    assert!(error.to_string().contains("hardware keyboard"), "{error}");
    assert!(adb_text_script("a\u{7}b").is_err());
  }

  /// `input text` takes ONE argument: unquoted, `input text a b` types "a".
  /// A quote in the text must survive the device shell too.
  #[test]
  fn adb_text_survives_the_device_shell_as_one_argument() {
    assert_eq!(
      adb_text_script("hello world; rm -rf /sdcard").expect("ascii"),
      "input text 'hello world; rm -rf /sdcard'"
    );
    assert_eq!(
      adb_text_script("it's").expect("ascii"),
      "input text 'it'\\''s'"
    );
  }

  #[test]
  fn console_text_escaping_uses_the_consoles_own_sequences() {
    assert_eq!(console_text_escape("plain text"), "plain text");
    assert_eq!(console_text_escape("a\nb"), "a\\nb");
    assert_eq!(console_text_escape("a\\b"), "a\\\\b");
    assert_eq!(console_text_escape("a\tb"), "a\\tb");
    assert_eq!(console_text_escape("a\rb"), "a\\rb");
    assert_eq!(console_text_escape("a\u{7}b"), "a\\x07b");
    // `%s` is not special to the console, so it must survive untouched.
    assert_eq!(console_text_escape("a%sb"), "a%sb");
  }

  /// Escaped text must contain no control character, because
  /// `console::verb::Verb::EventText` refuses one — it would end the command.
  #[test]
  fn escaped_text_never_contains_a_control_character() {
    for raw in ["a\nb", "a\rb", "a\tb", "a\u{0}b", "a\u{1b}[0m"] {
      let escaped = console_text_escape(raw);
      assert!(
        !escaped.chars().any(char::is_control),
        "{raw:?} escaped to {escaped:?}, which still has a control character"
      );
      assert!(
        Verb::EventText { message: escaped }.validate().is_ok(),
        "{raw:?} must survive the console verb's own validation"
      );
    }
  }

  /// The longest text the live screen takes still goes through the console
  /// in lines it accepts, and the pieces join back to the text.
  #[test]
  fn long_text_is_cut_into_console_lines() {
    let text = format!("{}\n{}é", "a".repeat(MAX_TEXT_LEN - 8), "\u{7}");
    let chunks = console_text_chunks(&text, CONSOLE_TEXT_CHUNK);
    assert!(chunks.len() > 1);
    assert_eq!(chunks.concat(), text);
    for chunk in &chunks {
      let message = console_text_escape(chunk);
      assert!(message.len() <= CONSOLE_TEXT_CHUNK);
      assert!(Verb::EventText { message }.validate().is_ok());
    }
    assert_eq!(console_text_chunks("hi", CONSOLE_TEXT_CHUNK), vec!["hi"]);
  }

  #[test]
  fn empty_and_oversized_text_are_refused() {
    assert!(
      check_text("")
        .expect_err("empty")
        .to_string()
        .contains("no text")
    );
    let long = "a".repeat(MAX_TEXT_LEN + 1);
    let error = check_text(&long).expect_err("too long");
    assert!(
      error.to_string().contains(&MAX_TEXT_LEN.to_string()),
      "{error}"
    );
    assert!(check_text("ok").is_ok());
  }

  // -- argv ---------------------------------------------------------------

  #[test]
  fn the_input_command_lines_match_the_devices_own_usage() {
    assert_eq!(
      tap_argv(DevicePoint::new(789, 667)),
      vec!["input", "tap", "789", "667"]
    );
    assert_eq!(
      swipe_argv(DevicePoint::new(1, 2), DevicePoint::new(3, 4), 300),
      vec!["input", "swipe", "1", "2", "3", "4", "300"]
    );
    assert_eq!(
      key_argv(&parse_key("HOME").expect("key"), false, 1),
      vec!["input", "keyevent", "HOME"]
    );
    assert_eq!(
      key_argv(&parse_key("POWER").expect("key"), true, 1),
      vec!["input", "keyevent", "--longpress", "POWER"]
    );
  }

  /// `input tap` has no hold, so a long press is a swipe that does not move.
  #[test]
  fn a_long_press_is_a_zero_distance_swipe() {
    assert_eq!(
      long_press_argv(DevicePoint::new(5, 6), 800),
      vec!["input", "swipe", "5", "6", "5", "6", "800"]
    );
    // Even a zero hold must not become a zero-duration swipe.
    assert_eq!(long_press_argv(DevicePoint::new(5, 6), 0)[6], "1");
  }

  /// `input swipe` blocks the device shell for its whole duration, so the
  /// bound is not cosmetic.
  #[test]
  fn a_swipe_duration_is_bounded_at_both_ends() {
    let zero = swipe_argv(DevicePoint::new(0, 0), DevicePoint::new(1, 1), 0);
    assert_eq!(zero[6], "1");
    let huge = swipe_argv(DevicePoint::new(0, 0), DevicePoint::new(1, 1), 10_000_000);
    assert_eq!(huge[6], MAX_SWIPE_MS.to_string());
  }

  /// A held key repeats inside one `input keyevent` line, and the count is
  /// bounded so a stuck key cannot build a huge command.
  #[test]
  fn a_held_key_repeats_in_one_command() {
    let key = parse_key("DEL").expect("key");
    assert_eq!(
      key_argv(&key, false, 3),
      vec!["input", "keyevent", "DEL", "DEL", "DEL"]
    );
    assert_eq!(key_argv(&key, false, 0).len(), 3);
    assert_eq!(
      key_argv(&key, false, 1000).len(),
      2 + MAX_KEY_REPEAT as usize
    );
  }

  #[test]
  fn a_pointer_phase_holds_the_button_until_it_lifts() {
    assert_eq!(PointerPhase::Down.button(), 1);
    assert_eq!(PointerPhase::Move.button(), 1);
    assert_eq!(PointerPhase::Up.button(), 0);
    assert_eq!(PointerPhase::Cancel.button(), 0);
    assert_eq!(PointerPhase::Cancel.motion_word(), "CANCEL");
  }

  /// Without a known rotation there is no panel point, so a console gesture
  /// cannot be placed and the adb path is used.
  #[test]
  fn a_placement_turns_screen_points_onto_the_panel() {
    let screen = Geometry::new(2400, 1080);
    let known = Placement {
      screen,
      rotation: Some(Rotation::R270),
    };
    assert_eq!(
      known.panel(DevicePoint::new(2200, 300)),
      Some(DevicePoint::new(300, 199))
    );
    let unknown = Placement {
      screen,
      rotation: None,
    };
    assert_eq!(unknown.panel(DevicePoint::new(1, 1)), None);
  }

  // -- reading input's complaints -----------------------------------------

  /// Captured verbatim from `adb shell "input tap abc def"` on this machine.
  #[test]
  fn a_java_stack_trace_becomes_one_sentence() {
    let stderr = "\nException occurred while executing 'tap':\njava.lang.IllegalArgumentException: \
                  Error: Invalid arguments for command: tap\n\tat \
                  com.android.server.input.InputShellCommand.onCommand(InputShellCommand.java:313)\
                  \n\tat android.os.ShellCommand.exec(ShellCommand.java:38)\n";
    assert_eq!(
      summarise_input_failure("", stderr).as_deref(),
      Some("Invalid arguments for command: tap")
    );
  }

  /// The other real trace: `adb shell "input tap 100"`.
  #[test]
  fn a_missing_argument_trace_keeps_the_quoted_value() {
    let stderr = "\nException occurred while executing 'tap':\njava.lang.IllegalArgumentException: \
                  Argument expected after \"100\"\n\tat com.android.modules.utils\n";
    assert_eq!(
      summarise_input_failure("", stderr).as_deref(),
      Some("Argument expected after \"100\"")
    );
  }

  /// `input bogusverb` exits **0** and prints this to stdout, which is exactly
  /// why the exit code alone is not enough.
  #[test]
  fn an_unknown_command_on_stdout_is_caught_even_though_it_exits_zero() {
    assert_eq!(
      summarise_input_failure("Unknown command: bogusverb\n", "").as_deref(),
      Some("Unknown command: bogusverb")
    );
  }

  #[test]
  fn a_clean_run_produces_no_complaint() {
    assert_eq!(summarise_input_failure("", ""), None);
    assert_eq!(summarise_input_failure("  \n\n", "   "), None);
  }

  /// Anything unrecognised still surfaces rather than being swallowed.
  #[test]
  fn unrecognised_output_is_passed_through_as_the_reason() {
    assert_eq!(
      summarise_input_failure("", "some other trouble\n").as_deref(),
      Some("some other trouble")
    );
  }

  #[test]
  fn a_line_that_merely_contains_a_colon_is_not_mistaken_for_an_exception() {
    assert_eq!(java_exception_message("size: 1080x2424"), None);
    assert_eq!(java_exception_message("no colon here"), None);
    assert_eq!(java_exception_message("java.lang.Foo: "), None);
    assert_eq!(
      java_exception_message("java.lang.IllegalStateException: boom").as_deref(),
      Some("boom")
    );
    assert_eq!(
      java_exception_message("java.lang.AssertionError: boom").as_deref(),
      Some("boom")
    );
  }

  // -- interpolation ------------------------------------------------------

  #[test]
  fn interpolation_includes_both_endpoints_and_stays_on_the_line() {
    let from = DevicePoint::new(100, 200);
    let to = DevicePoint::new(200, 400);
    let points = interpolate(from, to, 4, PIXEL);
    assert_eq!(points.len(), 5);
    assert_eq!(points[0], from);
    assert_eq!(points[4], to);
    assert_eq!(points[2], DevicePoint::new(150, 300));
  }

  #[test]
  fn interpolation_clamps_to_the_frame_and_survives_zero_steps() {
    let points = interpolate(
      DevicePoint::new(0, 0),
      DevicePoint::new(5000, 5000),
      2,
      PIXEL,
    );
    assert_eq!(points.last().copied(), Some(DevicePoint::new(1079, 2423)));
    let degenerate = interpolate(DevicePoint::new(1, 1), DevicePoint::new(9, 9), 0, PIXEL);
    assert_eq!(degenerate.len(), 2, "zero steps still needs both ends");
  }

  // -- shapes the frontend sees -------------------------------------------

  #[test]
  fn an_injection_result_serialises_with_its_path() {
    let json = serde_json::to_value(Injected {
      device_id: "dev-1".to_string(),
      path: InputPath::Console,
      fell_back: true,
      note: Some("why".to_string()),
    })
    .expect("encode");
    assert_eq!(json["deviceId"], "dev-1");
    assert_eq!(json["path"], "console");
    assert_eq!(json["fellBack"], true);
    assert_eq!(json["note"], "why");
  }

  #[test]
  fn the_fit_spellings_the_frontend_sends_are_accepted() {
    for (json, expected) in [
      ("\"contain\"", Fit::Contain),
      ("\"cover\"", Fit::Cover),
      ("\"fill\"", Fit::Fill),
    ] {
      assert_eq!(serde_json::from_str::<Fit>(json).expect(json), expected);
    }
    assert_eq!(Fit::default(), Fit::Contain);
  }

  #[test]
  fn a_tile_and_a_point_round_trip_as_camel_case() {
    let decoded: Tile = serde_json::from_str(r#"{"width":320,"height":720}"#).expect("decode");
    assert_eq!(decoded, tile(320.0, 720.0));
    let point: DevicePoint = serde_json::from_str(r#"{"x":5,"y":6}"#).expect("decode");
    assert_eq!(point, DevicePoint::new(5, 6));
  }

  #[test]
  fn the_console_pointer_verb_is_the_touch_screen_with_the_right_button_mask() {
    // `event mouse <x> <y> <device> <buttonstate>`; device 0 is the touch
    // screen and button 1 is the left button, both from the console's own help.
    assert_eq!(
      mouse_verb(DevicePoint::new(789, 667), 1).render(),
      "event mouse 789 667 0 1"
    );
    assert_eq!(
      mouse_verb(DevicePoint::new(789, 667), 0).render(),
      "event mouse 789 667 0 0"
    );
  }
}
