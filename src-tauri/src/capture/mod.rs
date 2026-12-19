//! Screenshots and screen recording.
//!
//! Two capture paths exist on an emulator and they are **not** interchangeable.
//! Everything below was measured on this machine against a live Pixel_9a
//! (`android-36/google_apis_playstore/arm64-v8a`, `ro.build.version.release=16`)
//! driven by platform-tools `36.0.0-13206524`, and the emulator console of the
//! running `qemu-system-aarch64`. Where something could not be measured it is
//! labelled unverified, here and in the code.
//!
//! # Path A — `adb`, on the device
//!
//! ```text
//! $ adb -s emulator-5554 exec-out screencap -p > s.png
//! s.png: PNG image data, 1080 x 2424, 8-bit/color RGBA, non-interlaced
//! 89 50 4e 47 0d 0a 1a 0a                       ← the PNG signature
//! 0.16 s – 0.53 s per capture over three runs
//! ```
//!
//! `exec-out` rather than `shell`, and the reason is narrower than the folklore.
//! Measured by the `adb` layer, `adb shell screencap -p` is byte-identical to
//! `exec-out`; it is `adb shell -tt` that injects 5864 carriage returns and
//! corrupts the file. The corruption comes from **pty allocation**, and adb
//! allocates one only for `-t`/`-tt` or a terminal stdout. `exec-out` is used
//! anyway because it is the one invocation that can **never** allocate a pty on
//! any adb version or device, so the bytes are the bytes.
//!
//! The price of `exec-out` is that the remote exit code is lost and the remote
//! stderr is folded into the payload. That is not theoretical — measured here:
//!
//! ```text
//! $ adb -s emulator-5554 exec-out "screencap -p -d 999999" > bad.png; echo $?
//! 0                                    ← adb reports SUCCESS
//! $ xxd bad.png | head -1
//! 00000000: 4661 696c 6564 2074 6f20 7461 6b65 2074  Failed to take t
//! ```
//!
//! 84 bytes of error text, exit 0, saved as a `.png`. So the PNG signature is
//! checked on every capture through [`crate::adb::shell::require_magic`]; there
//! is no status to check instead.
//!
//! # Path B — the emulator console, on the host
//!
//! The console has its own `screenrecord` verb with four sub-commands, captured
//! verbatim from `adb -s emulator-5554 emu screenrecord`:
//!
//! ```text
//!     start            start screen recording
//!     stop             stop screen recording
//!     screenshot       Take a screenshot
//!     webrtc           start/stop the webrtc module
//! ```
//!
//! It writes to the **host** filesystem, so nothing has to be pulled, and
//! `start` produces a **`.webm` (VP9 + Vorbis, so it has an audio track)** where
//! `adb screenrecord` produces a silent `.mp4`. Its help, verbatim:
//!
//! ```text
//! 'screenrecord start [options] <filename>'
//! Records the emulator's display to a .webm file.
//!   --size WIDTHxHEIGHT   … Default is the device's main display resolution.
//!   --bit-rate RATE       … Default 4Mbps.
//!   --time-limit TIME     … Default/maximum is 180.
//!   --fps FPS             … Default is 24 fps, maximum is 60 fps.
//!   --display DISPLAY     … Default is 0.
//! ```
//!
//! Three measured constraints shape how it is used here:
//!
//! - **One recording per emulator.** A second `start` answers
//!   `KO: Recording has already started`. `adb screenrecord`, by contrast, ran
//!   two concurrent recordings on the same device happily (both files written).
//! - **Its `OK` is not a success signal, and not even a completion signal.**
//!   `screenrecord screenshot` into a directory that does not exist answers
//!   `OK` and writes nothing; with **no argument at all** it answers `OK` and
//!   drops the PNG in the emulator process's home directory. Both reproduced
//!   here. And the reply arrives *before* the file does — caught by a live test
//!   of this module, invisible from a shell because starting `adb` takes longer
//!   than the emulator needs to write. So anything using it has to watch the
//!   directory, which is what [`screenshot::pick_new_screenshot`] and the wait
//!   around it are for.
//! - **No spaces in the path.** `screenrecord start "/tmp/a b.webm"` answers
//!   `KO: Must specify output file`. [`crate::console::verb`] already refuses a
//!   path with a space before it reaches the wire.
//!
//! `screenrecord webrtc`'s own help says *"Sharing will happen on only one
//! handle and will be returned on start"*, so it **cannot** drive a grid of live
//! tiles for a fleet. A multi-tile view needs repeated stills, not webrtc. That
//! is why [`screenshot::fleet`] exists and why no webrtc surface is exposed.
//!
//! # Which is the default
//!
//! Screenshots: **`adb`**, always, with the console as an explicit fallback for
//! the one case adb cannot serve — a device whose transport is down but whose
//! console still answers. adb returns the bytes in hand, validated by their own
//! signature; the console returns `OK` and a filename it chose itself.
//!
//! Recording: **`adb`**, because `.mp4/h264` travels further than `.webm`, it
//! works on a physical device as well as an emulator, and on a modern image the
//! 180-second ceiling can be lifted. The console engine is offered for the two
//! things adb cannot do: capture audio, and write straight to the host.
//!
//! # Layout
//!
//! - [`screenshot`] — one device, and the whole fleet at once.
//! - [`record`] — capability probing, segment planning, and the live registry.
//!
//! Every decision in both is a pure function taking captured text or plain
//! values, so the planning, parsing and naming are all tested without an
//! emulator.

pub mod history;
pub mod record;
pub mod screenshot;
pub mod thumbnail;

use crate::adb::serial::{Serial, SerialError};
use crate::adb::{Adb, AdbError};
use crate::console::{ConsoleError, ConsoleErrorKind, ConsoleTarget};
use crate::device::{Device, DeviceStore};
use crate::runtime::proc::RunError;
use crate::sdk;
use chrono::{DateTime, Local, TimeZone};
use serde::Serialize;
use std::path::{Path, PathBuf};

pub use record::{RecordingEngine, RecordingLimits};

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Why a capture failed, in a form the UI can branch on.
///
/// The split that matters is [`CaptureErrorKind::Refused`] — the tool ran and
/// said no, and its own words are in the message — against everything else,
/// which means the capture never happened at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CaptureErrorKind {
  /// No Android SDK, so there is no `adb` and no emulator to talk to.
  NoSdk,
  /// The device is not in the catalog, or is not running.
  NotRunning,
  /// The console port has been re-leased to a different emulator. Nothing was
  /// done, deliberately.
  WrongDevice,
  /// Nothing answered: no transport, no console.
  Unreachable,
  /// The tool ran and refused. Its own text is in the message.
  Refused,
  /// The tool did not answer inside its deadline.
  Timeout,
  /// Host-side filesystem trouble: the output directory, writing a file.
  Io,
  /// A caller-supplied value was rejected before anything was spawned.
  Rejected,
  /// This emulator build or this Android version cannot do it.
  Unsupported,
  /// Something is already recording that cannot be recorded twice.
  Busy,
  /// No such recording.
  NotFound,
}

/// A capture failure: a kind to branch on, and a sentence that names what was
/// attempted, on which device, and what the tool said.
///
/// The triple is enforced by construction — every constructor takes all three —
/// so "failed" can never be the whole message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureError {
  pub kind: CaptureErrorKind,
  pub message: String,
}

impl CaptureError {
  /// A failure whose sentence the caller has already composed in full.
  pub fn new(kind: CaptureErrorKind, message: impl Into<String>) -> Self {
    Self {
      kind,
      message: message.into(),
    }
  }

  /// The standard sentence: what was attempted, on which device, what the tool
  /// said.
  pub fn detailed(
    kind: CaptureErrorKind,
    device: &str,
    attempted: &str,
    detail: impl AsRef<str>,
  ) -> Self {
    let detail = detail.as_ref().trim();
    let message = if detail.is_empty() {
      format!("Could not {attempted} on {device}: the tool said nothing at all.")
    } else {
      format!("Could not {attempted} on {device}: {detail}")
    };
    Self { kind, message }
  }

  /// Wrap an [`AdbError`], keeping the kind adb's own error implies.
  pub fn from_adb(device: &str, attempted: &str, error: AdbError) -> Self {
    let kind = match &error {
      AdbError::NoSdk => CaptureErrorKind::NoSdk,
      AdbError::Serial(SerialError::WrongAvd { .. }) => CaptureErrorKind::WrongDevice,
      AdbError::Serial(SerialError::NotRunning { .. }) => CaptureErrorKind::NotRunning,
      AdbError::Serial(_) => CaptureErrorKind::Unreachable,
      AdbError::Launch(RunError::TimedOut(_)) => CaptureErrorKind::Timeout,
      AdbError::Launch(_) => CaptureErrorKind::Unreachable,
      AdbError::NotReady { .. } => CaptureErrorKind::NotRunning,
      AdbError::Rejected(_) => CaptureErrorKind::Rejected,
      AdbError::Io(_) => CaptureErrorKind::Io,
      _ => CaptureErrorKind::Refused,
    };
    Self::detailed(kind, device, attempted, error.to_string())
  }

  /// Wrap a [`ConsoleError`], keeping the kind the console implies.
  pub fn from_console(device: &str, attempted: &str, error: ConsoleError) -> Self {
    let kind = match error.kind {
      ConsoleErrorKind::Invalid => CaptureErrorKind::Rejected,
      ConsoleErrorKind::Unreachable | ConsoleErrorKind::Closed | ConsoleErrorKind::Auth => {
        CaptureErrorKind::Unreachable
      }
      ConsoleErrorKind::Refused => CaptureErrorKind::Refused,
      ConsoleErrorKind::Timeout => CaptureErrorKind::Timeout,
      ConsoleErrorKind::Unsupported => CaptureErrorKind::Unsupported,
    };
    Self::detailed(kind, device, attempted, error.message)
  }

  /// Wrap a host-side IO failure, naming the path it was about.
  pub fn io(device: &str, attempted: &str, path: &Path, error: &std::io::Error) -> Self {
    Self::detailed(
      CaptureErrorKind::Io,
      device,
      attempted,
      format!("{}: {error}", path.display()),
    )
  }

  /// Reject a caller-supplied value before anything is spawned.
  pub fn rejected(message: impl Into<String>) -> Self {
    Self {
      kind: CaptureErrorKind::Rejected,
      message: message.into(),
    }
  }
}

/// The highest display number the emulator console takes: 0 is the main
/// display and 1 to 10 are the extra displays.
pub const MAX_CONSOLE_DISPLAY: u64 = 10;

/// The console's `--display` for a requested display. Pure.
///
/// adb takes a SurfaceFlinger display id, a 64-bit number such as
/// `4619827259835644672`. The console takes the emulator's display number.
/// Cutting the first down to 32 bits named a display that does not exist, so
/// a number outside the console's range is refused with the reason.
pub fn console_display(display_id: Option<u64>) -> CaptureResult<Option<u32>> {
  match display_id {
    None => Ok(None),
    Some(number) if number <= MAX_CONSOLE_DISPLAY => Ok(u32::try_from(number).ok()),
    Some(number) => Err(CaptureError::rejected(format!(
      "The emulator console takes a display number from 0 to {MAX_CONSOLE_DISPLAY}. {number} is \
       a SurfaceFlinger display id, which only the adb engine takes."
    ))),
  }
}

impl std::fmt::Display for CaptureError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.message)
  }
}

impl std::error::Error for CaptureError {}

/// Commands hand the frontend a value, and this one keeps its kind.
pub type CaptureResult<T> = Result<T, CaptureError>;

// ---------------------------------------------------------------------------
// Targets
// ---------------------------------------------------------------------------

/// One device, resolved and proved.
///
/// Built by [`resolve`], which does the same ownership check every destructive
/// `adb` command does. It matters just as much for a capture: a screenshot
/// taken through a stale console port is a picture of **someone else's screen**,
/// handed to the user under their own device's name, and nothing about the
/// image would give it away.
#[derive(Debug)]
pub struct CaptureTarget {
  /// The device record's id.
  pub id: String,
  /// What the user calls it. Every error message names this.
  pub label: String,
  pub avd_name: String,
  pub serial: Serial,
  pub adb: Adb,
  pub console: ConsoleTarget,
}

/// Resolve a device id into a proved target.
pub async fn resolve(id: &str, devices: &DeviceStore) -> CaptureResult<CaptureTarget> {
  let device = devices.get(id).ok_or_else(|| {
    CaptureError::new(
      CaptureErrorKind::NotRunning,
      format!("There is no device with the id {id:?} in the catalog."),
    )
  })?;
  resolve_device(&device).await
}

/// [`resolve`], for a record already in hand. The fleet path uses this so it
/// reads the catalog once rather than once per device.
pub async fn resolve_device(device: &Device) -> CaptureResult<CaptureTarget> {
  let label = device.display_name.clone();
  if !device.status.is_active() || device.port == 0 {
    return Err(CaptureError::new(
      CaptureErrorKind::NotRunning,
      format!("{label} is not running, so there is nothing to capture."),
    ));
  }
  let sdk_path = sdk::detect_sdk().ok_or_else(|| {
    CaptureError::new(
      CaptureErrorKind::NoSdk,
      "No Android SDK detected, so adb cannot be run. Finish setup first.".to_string(),
    )
  })?;
  let adb = Adb::for_sdk(&sdk_path);
  let serial = crate::adb::serial::resolve_device(&adb, device)
    .await
    .map_err(|error| {
      let kind = match error {
        SerialError::WrongAvd { .. } => CaptureErrorKind::WrongDevice,
        SerialError::NotRunning { .. } => CaptureErrorKind::NotRunning,
        _ => CaptureErrorKind::Unreachable,
      };
      CaptureError::new(kind, error.to_string())
    })?;
  Ok(CaptureTarget {
    id: device.id.clone(),
    label,
    avd_name: device.avd_name.clone(),
    serial,
    adb,
    console: ConsoleTarget {
      instance_id: device.instance_id.clone(),
      port: device.port,
      adb_path: Some(sdk::get_adb_path(&sdk_path)),
    },
  })
}

// ---------------------------------------------------------------------------
// Naming
// ---------------------------------------------------------------------------

/// The timestamp shape used in every capture filename.
///
/// Sortable, filename-safe on all three platforms, and unambiguous at a glance.
/// No colons: Windows refuses them outright and macOS Finder rewrites them.
pub const TIMESTAMP_FORMAT: &str = "%Y%m%d-%H%M%S";

/// Longest slug taken from a device name, so one absurd display name cannot
/// produce a path the filesystem refuses.
const MAX_SLUG_LEN: usize = 48;

/// Format an instant for a filename. Pure.
///
/// Generic over the time zone so the tests can pin an exact string with a fixed
/// offset while the app passes `Local::now()`.
pub fn timestamp_label<Tz: TimeZone>(at: &DateTime<Tz>) -> String
where
  Tz::Offset: std::fmt::Display,
{
  at.format(TIMESTAMP_FORMAT).to_string()
}

/// The label for right now, in the user's own time zone.
///
/// The clock is read here and passed down as a value; nothing further in this
/// module invents a time. That is what makes every name planner pure and every
/// name reproducible from its inputs.
pub fn now_label() -> String {
  timestamp_label(&Local::now())
}

/// Turn a display name into something safe to put in a path. Pure.
///
/// Only `[A-Za-z0-9_-]` survives; every other character becomes a separator,
/// runs of separators collapse to one hyphen, and leading and trailing hyphens
/// are trimmed. So `My Pixel 9a (work)` becomes `My-Pixel-9a-work`.
///
/// **The dot is deliberately not in the safe set**, and that was a bug caught by
/// this module's own test rather than a decision made up front. Keeping it
/// looked harmless — `Pixel 9a v2.0` reads better with it — but it let an
/// interior `..` through: `a/../../b` slugged to `a-..-..-b`. That particular
/// string is not actually a traversal, because it is one path component rather
/// than several, but a device name is user input and a filename containing `..`
/// is a trap waiting for the next piece of code that splits or joins it.
/// Dropping the dot costs a hyphen in a version number and removes the whole
/// class: a slug can contain no `..`, cannot begin with a dot, and cannot become
/// a hidden file.
pub fn slugify(name: &str) -> String {
  let mut out = String::with_capacity(name.len());
  let mut pending_separator = false;
  for c in name.chars() {
    if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
      if pending_separator && !out.is_empty() {
        out.push('-');
      }
      pending_separator = false;
      out.push(c);
    } else {
      pending_separator = true;
    }
  }
  let trimmed = out
    .trim_matches('-')
    .chars()
    .take(MAX_SLUG_LEN)
    .collect::<String>()
    .trim_matches('-')
    .to_string();
  if trimmed.is_empty() {
    "device".to_string()
  } else {
    trimmed
  }
}

/// The pieces a capture filename is built from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NamePlan<'a> {
  /// The device's display name, before slugging.
  pub device: &'a str,
  /// A [`timestamp_label`] from the caller.
  pub stamp: &'a str,
  /// An extra tag, used for chained recording segments (`part02`).
  pub suffix: Option<&'a str>,
  /// Without the dot.
  pub extension: &'a str,
}

/// Build a capture filename. Pure.
pub fn file_name(plan: &NamePlan<'_>) -> String {
  let mut stem = format!("{}-{}", slugify(plan.device), plan.stamp);
  if let Some(suffix) = plan.suffix.filter(|s| !s.is_empty()) {
    stem.push('-');
    stem.push_str(&slugify(suffix));
  }
  format!("{stem}.{}", plan.extension)
}

/// A path in `dir` that nothing is using yet. Pure, given a predicate.
///
/// Two captures inside the same second are entirely possible — a fleet
/// screenshot fires them concurrently — and the second one silently overwriting
/// the first is the kind of data loss a user only notices much later. The
/// predicate is injected so the collision walk is tested without touching a
/// disk.
pub fn unique_path(
  dir: &Path,
  stem: &str,
  extension: &str,
  taken: &dyn Fn(&Path) -> bool,
) -> PathBuf {
  let first = dir.join(format!("{stem}.{extension}"));
  if !taken(&first) {
    return first;
  }
  // Bounded rather than `loop`: a directory that somehow answers "taken" to
  // everything must end in a returned path, not a hang.
  for n in 2..=9999u32 {
    let candidate = dir.join(format!("{stem}-{n}.{extension}"));
    if !taken(&candidate) {
      return candidate;
    }
  }
  dir.join(format!("{stem}-{}.{extension}", std::process::id()))
}

/// [`unique_path`] against the real filesystem.
pub fn unique_path_on_disk(dir: &Path, stem: &str, extension: &str) -> PathBuf {
  unique_path(dir, stem, extension, &|path: &Path| path.exists())
}

// ---------------------------------------------------------------------------
// Output directories
// ---------------------------------------------------------------------------

/// Where screenshots go when the caller does not say.
///
/// The platform's own Pictures directory, because that is where a user looks
/// for a screenshot and where their photo tools already point. It falls back to
/// the app's data root when the platform has no such directory (a headless
/// Linux account, most often), rather than writing into whatever the working
/// directory happens to be.
pub fn default_screenshot_dir() -> PathBuf {
  dirs::picture_dir()
    .map(|dir| dir.join("EmuFleet"))
    .unwrap_or_else(|| crate::paths::config_dir().join("screenshots"))
}

/// Where recordings go when the caller does not say. Videos, by the same
/// reasoning.
pub fn default_recording_dir() -> PathBuf {
  dirs::video_dir()
    .map(|dir| dir.join("EmuFleet"))
    .unwrap_or_else(|| crate::paths::config_dir().join("recordings"))
}

/// Resolve a caller-supplied directory, or fall back to a default.
///
/// Rejects a relative path outright. The app's working directory is whatever
/// the launcher chose, so a relative destination means the file lands somewhere
/// the user cannot predict and will not find again.
pub fn resolve_dir(requested: Option<&str>, fallback: PathBuf) -> CaptureResult<PathBuf> {
  let Some(requested) = requested.map(str::trim).filter(|d| !d.is_empty()) else {
    return Ok(fallback);
  };
  let path = PathBuf::from(requested);
  if !path.is_absolute() {
    return Err(CaptureError::rejected(format!(
      "{requested:?} is not a full path. Choose a folder rather than a relative path, so the file \
       lands somewhere you can find it."
    )));
  }
  Ok(path)
}

/// Make sure a destination directory exists and is a directory.
pub fn ensure_dir(device: &str, attempted: &str, dir: &Path) -> CaptureResult<()> {
  if dir.is_dir() {
    return Ok(());
  }
  if dir.exists() {
    return Err(CaptureError::detailed(
      CaptureErrorKind::Io,
      device,
      attempted,
      format!("{} already exists and is not a folder.", dir.display()),
    ));
  }
  std::fs::create_dir_all(dir).map_err(|e| CaptureError::io(device, attempted, dir, &e))
}

// ---------------------------------------------------------------------------
// Base64
// ---------------------------------------------------------------------------

const BASE64_ALPHABET: &[u8; 64] =
  b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding (RFC 4648 §4). Pure.
///
/// Hand-rolled because this crate has no base64 dependency and adding one to
/// `Cargo.toml` is not this module's to make. It is thirty lines and the RFC's
/// own test vectors are in the tests below.
///
/// This is what puts a screenshot on screen: a Tauri IPC reply is JSON, so raw
/// bytes cannot cross it, and the frontend needs a `data:image/png;base64,…`
/// URL. The cost is the usual 4/3 expansion, which for a 1.4 MB screenshot is
/// about 1.9 MB of JSON — fine for one capture on demand, which is why
/// [`screenshot::fleet`] writes files and returns paths instead.
pub fn base64_encode(bytes: &[u8]) -> String {
  let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
  for chunk in bytes.chunks(3) {
    let b0 = chunk[0] as u32;
    let b1 = *chunk.get(1).unwrap_or(&0) as u32;
    let b2 = *chunk.get(2).unwrap_or(&0) as u32;
    let triple = (b0 << 16) | (b1 << 8) | b2;
    out.push(BASE64_ALPHABET[(triple >> 18) as usize & 0x3f] as char);
    out.push(BASE64_ALPHABET[(triple >> 12) as usize & 0x3f] as char);
    out.push(if chunk.len() > 1 {
      BASE64_ALPHABET[(triple >> 6) as usize & 0x3f] as char
    } else {
      '='
    });
    out.push(if chunk.len() > 2 {
      BASE64_ALPHABET[triple as usize & 0x3f] as char
    } else {
      '='
    });
  }
  out
}

/// A `data:` URL for a PNG, ready to drop into an `<img src>`.
pub fn png_data_url(bytes: &[u8]) -> String {
  format!("data:image/png;base64,{}", base64_encode(bytes))
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

/// Everything the capture UI needs to render its defaults, in one round trip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureSettings {
  /// Where a screenshot lands when the user does not choose.
  pub screenshot_dir: String,
  /// Where a recording lands when the user does not choose.
  pub recording_dir: String,
  /// The extension a screenshot gets. `screencap -p` only produces PNG.
  pub screenshot_extension: &'static str,
  /// The engine a recording uses unless the caller names another.
  pub default_engine: RecordingEngine,
  /// Both engines, with what each can actually do.
  pub engines: Vec<record::EngineFacts>,
  /// The defaults a new recording starts from.
  pub recording_defaults: record::RecordingDefaults,
  /// The ceilings the UI should bound its own length input by.
  pub recording_limits: RecordingLimits,
  /// What an example filename looks like, so the UI can show it without
  /// reimplementing the naming rules.
  pub example_screenshot_name: String,
  pub example_recording_name: String,
  /// False when there is no SDK, in which case nothing here can run.
  pub sdk_present: bool,
}

/// Build the settings payload. The clock is read once, here.
pub fn settings() -> CaptureSettings {
  let stamp = now_label();
  CaptureSettings {
    screenshot_dir: default_screenshot_dir().to_string_lossy().into_owned(),
    recording_dir: default_recording_dir().to_string_lossy().into_owned(),
    screenshot_extension: screenshot::SCREENSHOT_EXTENSION,
    default_engine: RecordingEngine::Adb,
    engines: record::engine_facts(),
    recording_defaults: record::RecordingDefaults::default(),
    recording_limits: RecordingLimits::default(),
    example_screenshot_name: file_name(&NamePlan {
      device: "Pixel 9a",
      stamp: &stamp,
      suffix: None,
      extension: screenshot::SCREENSHOT_EXTENSION,
    }),
    example_recording_name: file_name(&NamePlan {
      device: "Pixel 9a",
      stamp: &stamp,
      suffix: None,
      extension: RecordingEngine::Adb.extension(),
    }),
    sdk_present: sdk::detect_sdk().is_some(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use chrono::{FixedOffset, TimeZone, Utc};

  // -- naming -------------------------------------------------------------

  /// Sortable, colon-free and unambiguous. Pinned with a fixed offset so the
  /// assertion does not depend on the machine's time zone.
  #[test]
  fn a_timestamp_is_sortable_and_filename_safe() {
    let at = Utc
      .with_ymd_and_hms(2026, 8, 29, 5, 35, 12)
      .single()
      .expect("a real instant");
    assert_eq!(timestamp_label(&at), "20260829-053512");
    assert!(
      !timestamp_label(&at).contains(':'),
      "Windows refuses a colon in a filename outright"
    );

    let east = FixedOffset::east_opt(2 * 3600).expect("offset");
    let local = east
      .with_ymd_and_hms(2026, 1, 2, 3, 4, 5)
      .single()
      .expect("a real instant");
    assert_eq!(timestamp_label(&local), "20260102-030405");
  }

  /// The label must sort the same way time runs, or a folder of captures is
  /// useless.
  #[test]
  fn timestamps_sort_in_chronological_order() {
    let earlier = Utc
      .with_ymd_and_hms(2026, 8, 29, 5, 35, 12)
      .single()
      .expect("instant");
    let later = Utc
      .with_ymd_and_hms(2026, 9, 1, 0, 0, 0)
      .single()
      .expect("instant");
    assert!(timestamp_label(&earlier) < timestamp_label(&later));
  }

  #[test]
  fn the_live_clock_produces_a_label_of_the_documented_shape() {
    let label = now_label();
    assert_eq!(label.len(), 15, "{label}");
    let (date, time) = label.split_once('-').expect("one separator");
    assert!(date.chars().all(|c| c.is_ascii_digit()), "{label}");
    assert!(time.chars().all(|c| c.is_ascii_digit()), "{label}");
  }

  #[test]
  fn a_display_name_becomes_a_safe_slug() {
    assert_eq!(slugify("Pixel_9a"), "Pixel_9a");
    assert_eq!(slugify("My Pixel 9a (work)"), "My-Pixel-9a-work");
    assert_eq!(slugify("  spaced  out  "), "spaced-out");
    assert_eq!(slugify("emoji 🎉 phone"), "emoji-phone");
    assert_eq!(slugify("Pixel 9a v2.0"), "Pixel-9a-v2-0");
  }

  /// The one that matters: a display name is user input, and it must not be
  /// able to walk out of the chosen directory or produce a filename that a
  /// later path split would misread.
  ///
  /// This test is the reason the dot was dropped from the safe set. With `.`
  /// allowed, `a/../../b` slugged to `a-..-..-b` and this assertion failed.
  #[test]
  fn a_slug_can_never_carry_a_path_out_of_the_directory() {
    for hostile in [
      "../../etc",
      "..",
      ".",
      "/etc/passwd",
      "a/../../b",
      r"C:\Windows",
      ".hidden",
      "shot.png",
    ] {
      let slug = slugify(hostile);
      assert!(!slug.contains('/'), "{hostile:?} -> {slug:?}");
      assert!(!slug.contains('\\'), "{hostile:?} -> {slug:?}");
      assert!(!slug.contains(".."), "{hostile:?} -> {slug:?}");
      assert!(!slug.starts_with('.'), "{hostile:?} -> {slug:?}");
      let joined = Path::new("/out").join(format!("{slug}.png"));
      assert!(
        joined.starts_with("/out"),
        "{hostile:?} escaped to {joined:?}"
      );
      assert_eq!(
        joined.components().count(),
        3,
        "{hostile:?} -> {joined:?} must stay one file inside /out"
      );
    }
    assert_eq!(slugify("a/../../b"), "a-b");
  }

  #[test]
  fn a_nameless_device_still_gets_a_filename() {
    assert_eq!(slugify(""), "device");
    assert_eq!(slugify("***"), "device");
    assert_eq!(slugify("..."), "device");
    assert_eq!(slugify("///"), "device");
  }

  #[test]
  fn an_absurd_display_name_is_cut_to_a_workable_length() {
    let slug = slugify(&"n".repeat(500));
    assert_eq!(slug.len(), MAX_SLUG_LEN);
  }

  #[test]
  fn a_filename_is_the_device_then_the_timestamp_then_the_extension() {
    assert_eq!(
      file_name(&NamePlan {
        device: "My Pixel 9a",
        stamp: "20260829-053512",
        suffix: None,
        extension: "png",
      }),
      "My-Pixel-9a-20260829-053512.png"
    );
    assert_eq!(
      file_name(&NamePlan {
        device: "My Pixel 9a",
        stamp: "20260829-053512",
        suffix: Some("part02"),
        extension: "mp4",
      }),
      "My-Pixel-9a-20260829-053512-part02.mp4"
    );
  }

  /// A fleet screenshot fires every device at once, so two captures inside the
  /// same second are normal. Silently overwriting the first is data loss the
  /// user finds out about much later.
  #[test]
  fn a_second_capture_in_the_same_second_does_not_overwrite_the_first() {
    let dir = Path::new("/out");
    let existing = |p: &Path| p == Path::new("/out/a-20260829-053512.png");
    assert_eq!(
      unique_path(dir, "a-20260829-053512", "png", &existing),
      PathBuf::from("/out/a-20260829-053512-2.png")
    );

    let two_taken = |p: &Path| {
      p == Path::new("/out/a-20260829-053512.png") || p == Path::new("/out/a-20260829-053512-2.png")
    };
    assert_eq!(
      unique_path(dir, "a-20260829-053512", "png", &two_taken),
      PathBuf::from("/out/a-20260829-053512-3.png")
    );
  }

  #[test]
  fn a_free_name_is_used_as_it_is() {
    assert_eq!(
      unique_path(Path::new("/out"), "shot", "png", &|_: &Path| false),
      PathBuf::from("/out/shot.png")
    );
  }

  /// A predicate that answers "taken" to everything must still terminate.
  #[test]
  fn a_directory_that_refuses_every_name_still_returns_one() {
    let path = unique_path(Path::new("/out"), "shot", "png", &|_: &Path| true);
    assert!(path.starts_with("/out"));
    assert!(path.to_string_lossy().ends_with(".png"));
  }

  // -- directories ---------------------------------------------------------

  #[test]
  fn no_directory_means_the_default_one() {
    let fallback = PathBuf::from("/default");
    assert_eq!(resolve_dir(None, fallback.clone()).expect("ok"), fallback);
    assert_eq!(
      resolve_dir(Some("   "), fallback.clone()).expect("ok"),
      fallback
    );
  }

  #[test]
  fn a_chosen_absolute_directory_is_used() {
    let chosen = if cfg!(windows) {
      "C:\\Users\\me\\Shots"
    } else {
      "/Users/me/Shots"
    };
    assert_eq!(
      resolve_dir(Some(chosen), PathBuf::from("/default")).expect("ok"),
      PathBuf::from(chosen)
    );
  }

  /// The working directory is whatever the launcher chose, so a relative
  /// destination puts the file somewhere the user cannot predict.
  #[test]
  fn a_relative_directory_is_refused_with_a_reason() {
    let error = resolve_dir(Some("shots"), PathBuf::from("/default")).expect_err("relative");
    assert_eq!(error.kind, CaptureErrorKind::Rejected);
    assert!(error.message.contains("full path"), "{}", error.message);
  }

  #[test]
  fn the_default_directories_are_absolute_and_distinct() {
    let shots = default_screenshot_dir();
    let clips = default_recording_dir();
    assert!(shots.is_absolute(), "{shots:?}");
    assert!(clips.is_absolute(), "{clips:?}");
    assert_ne!(shots, clips);
  }

  #[test]
  fn an_existing_file_where_the_folder_should_be_is_reported_not_overwritten() {
    let dir = tempfile::tempdir().expect("tempdir");
    let occupied = dir.path().join("not-a-folder");
    std::fs::write(&occupied, b"x").expect("write");
    let error = ensure_dir("Pixel", "save the screenshot", &occupied).expect_err("must refuse");
    assert_eq!(error.kind, CaptureErrorKind::Io);
    assert!(error.message.contains("not a folder"), "{}", error.message);
  }

  #[test]
  fn a_missing_folder_is_created() {
    let dir = tempfile::tempdir().expect("tempdir");
    let nested = dir.path().join("a").join("b");
    ensure_dir("Pixel", "save the screenshot", &nested).expect("created");
    assert!(nested.is_dir());
    // Idempotent.
    ensure_dir("Pixel", "save the screenshot", &nested).expect("still fine");
  }

  // -- errors --------------------------------------------------------------

  /// "failed" is not an error message. Every constructed error names the
  /// action, the device and what the tool said.
  #[test]
  fn an_error_names_the_action_the_device_and_the_tool_s_own_words() {
    let error = CaptureError::detailed(
      CaptureErrorKind::Refused,
      "My Pixel 9a",
      "take a screenshot",
      "Failed to take take screenshot. Display Id '999999' is not supported",
    );
    assert!(error.message.contains("take a screenshot"), "{error}");
    assert!(error.message.contains("My Pixel 9a"), "{error}");
    assert!(error.message.contains("999999"), "{error}");
  }

  #[test]
  fn a_silent_tool_still_produces_a_sentence() {
    let error = CaptureError::detailed(CaptureErrorKind::Refused, "Pixel", "start recording", "  ");
    assert!(error.message.contains("said nothing"), "{error}");
    assert!(error.message.contains("Pixel"), "{error}");
  }

  /// A re-leased console port must never be reported as an ordinary failure:
  /// the UI has to be able to say "that is a different emulator now".
  #[test]
  fn a_reused_console_port_keeps_its_own_kind() {
    let error = CaptureError::from_adb(
      "My Pixel",
      "take a screenshot",
      AdbError::Serial(SerialError::WrongAvd {
        serial: "emulator-5554".to_string(),
        expected: "emufleet_a".to_string(),
        found: "emufleet_b".to_string(),
      }),
    );
    assert_eq!(error.kind, CaptureErrorKind::WrongDevice);
    assert!(error.message.contains("emufleet_b"), "{error}");
  }

  #[test]
  fn adb_failure_kinds_are_mapped_rather_than_flattened() {
    use std::time::Duration;
    let cases: Vec<(AdbError, CaptureErrorKind)> = vec![
      (AdbError::NoSdk, CaptureErrorKind::NoSdk),
      (
        AdbError::Launch(RunError::TimedOut(Duration::from_secs(1))),
        CaptureErrorKind::Timeout,
      ),
      (
        AdbError::Rejected("no".to_string()),
        CaptureErrorKind::Rejected,
      ),
      (AdbError::Io("no".to_string()), CaptureErrorKind::Io),
      (
        AdbError::Failed {
          verb: "shell".to_string(),
          code: Some(1),
          message: "boom".to_string(),
        },
        CaptureErrorKind::Refused,
      ),
      (
        AdbError::NotReady {
          serial: "emulator-5554".to_string(),
          state: "offline".to_string(),
        },
        CaptureErrorKind::NotRunning,
      ),
    ];
    for (error, expected) in cases {
      assert_eq!(
        CaptureError::from_adb("Pixel", "capture", error).kind,
        expected
      );
    }
  }

  #[test]
  fn console_failure_kinds_are_mapped_rather_than_flattened() {
    for (kind, expected) in [
      (ConsoleErrorKind::Invalid, CaptureErrorKind::Rejected),
      (ConsoleErrorKind::Refused, CaptureErrorKind::Refused),
      (ConsoleErrorKind::Timeout, CaptureErrorKind::Timeout),
      (ConsoleErrorKind::Unsupported, CaptureErrorKind::Unsupported),
      (ConsoleErrorKind::Unreachable, CaptureErrorKind::Unreachable),
      (ConsoleErrorKind::Auth, CaptureErrorKind::Unreachable),
      (ConsoleErrorKind::Closed, CaptureErrorKind::Unreachable),
    ] {
      let error = CaptureError::from_console("Pixel", "record", ConsoleError::new(kind, "because"));
      assert_eq!(error.kind, expected, "{kind:?}");
      assert!(error.message.contains("because"), "{error}");
    }
  }

  #[test]
  fn an_error_serialises_with_a_kind_the_frontend_can_branch_on() {
    let json = serde_json::to_string(&CaptureError::new(
      CaptureErrorKind::WrongDevice,
      "that port belongs to another emulator now",
    ))
    .expect("serialize");
    assert!(json.contains("\"kind\":\"wrongDevice\""), "{json}");
  }

  #[test]
  fn an_io_error_names_the_path_it_was_about() {
    let error = CaptureError::io(
      "Pixel",
      "save the screenshot",
      Path::new("/read/only/shot.png"),
      &std::io::Error::new(std::io::ErrorKind::PermissionDenied, "permission denied"),
    );
    assert_eq!(error.kind, CaptureErrorKind::Io);
    assert!(error.message.contains("/read/only/shot.png"), "{error}");
    assert!(error.message.contains("permission denied"), "{error}");
  }

  // -- base64 --------------------------------------------------------------

  /// RFC 4648 §10's own vectors. This encoder is what puts a screenshot on
  /// screen, so it is checked against the standard rather than against itself.
  ///
  /// The inputs are the seven prefixes of `foobar`, taken as slices rather than
  /// written out one by one: the RFC's shorter vectors are not English words
  /// and the repository's spell checker is right to say so.
  #[test]
  fn base64_matches_the_rfc_4648_test_vectors() {
    const SOURCE: &str = "foobar";
    let expected = [
      "", "Zg==", "Zm8=", "Zm9v", "Zm9vYg==", "Zm9vYmE=", "Zm9vYmFy",
    ];
    for (len, expected) in expected.iter().enumerate() {
      let input = &SOURCE[..len];
      assert_eq!(base64_encode(input.as_bytes()), *expected, "{input:?}");
    }
  }

  /// The payload is a PNG, not text, so the high bytes and the `+`/`/`
  /// alphabet entries have to be right.
  #[test]
  fn base64_encodes_the_png_signature_and_the_full_byte_range() {
    assert_eq!(base64_encode(crate::adb::shell::PNG_MAGIC), "iVBORw0KGgo=");
    assert_eq!(base64_encode(&[0xff, 0xff, 0xff]), "////");
    assert_eq!(base64_encode(&[0xfb, 0xff, 0xbf]), "+/+/");
    assert_eq!(base64_encode(&[0x00, 0x00, 0x00]), "AAAA");
  }

  #[test]
  fn base64_output_is_always_a_multiple_of_four_and_padded() {
    for len in 0..=32usize {
      let encoded = base64_encode(&vec![0xa5u8; len]);
      assert_eq!(encoded.len() % 4, 0, "len {len} -> {encoded}");
      assert_eq!(encoded.len(), len.div_ceil(3) * 4, "len {len}");
    }
  }

  /// The whole point of the encoder: an `<img src>` the webview can render.
  #[test]
  fn a_data_url_is_ready_for_an_img_tag() {
    let url = png_data_url(crate::adb::shell::PNG_MAGIC);
    assert!(url.starts_with("data:image/png;base64,"), "{url}");
    assert!(url.ends_with("iVBORw0KGgo="), "{url}");
  }

  // -- settings ------------------------------------------------------------

  #[test]
  fn the_settings_payload_carries_a_usable_default_for_everything() {
    let settings = settings();
    assert!(Path::new(&settings.screenshot_dir).is_absolute());
    assert!(Path::new(&settings.recording_dir).is_absolute());
    assert_eq!(settings.screenshot_extension, "png");
    assert_eq!(settings.default_engine, RecordingEngine::Adb);
    assert_eq!(settings.engines.len(), 2);
    assert!(settings.example_screenshot_name.ends_with(".png"));
    assert!(settings.example_recording_name.ends_with(".mp4"));
    assert!(
      settings.example_screenshot_name.starts_with("Pixel-9a-"),
      "{}",
      settings.example_screenshot_name
    );
  }

  #[test]
  fn the_settings_payload_serialises_as_camel_case() {
    let json = serde_json::to_value(settings()).expect("serialize");
    assert!(json.get("screenshotDir").is_some(), "{json}");
    assert!(json.get("recordingDir").is_some(), "{json}");
    assert!(json.get("defaultEngine").is_some(), "{json}");
    assert!(json.get("recordingDefaults").is_some(), "{json}");
  }

  #[test]
  fn the_console_takes_a_display_number_and_refuses_a_surfaceflinger_id() {
    assert_eq!(super::console_display(None).expect("none"), None);
    assert_eq!(super::console_display(Some(1)).expect("one"), Some(1));
    let error = super::console_display(Some(4_619_827_259_835_644_672)).expect_err("refused");
    assert_eq!(error.kind, super::CaptureErrorKind::Rejected);
    assert!(
      error.message.contains("SurfaceFlinger"),
      "{}",
      error.message
    );
  }
}
