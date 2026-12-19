//! Screenshots: one device, or the whole fleet at once.
//!
//! # `exec-out screencap -p`, and why the bytes have to be checked
//!
//! Captured on this machine against a live Pixel_9a (API 36):
//!
//! ```text
//! $ adb -s emulator-5554 exec-out screencap -p > s.png
//! s.png: PNG image data, 1080 x 2424, 8-bit/color RGBA, non-interlaced
//! 89 50 4e 47 0d 0a 1a 0a  00 00 00 0d 49 48 44 52  ← signature, then IHDR
//! 00 00 04 38 00 00 09 78  08 06                    ← 1080 x 2424, depth 8, RGBA
//! …
//! 00 00 00 00 49 45 4e 44  ae 42 60 82              ← the IEND trailer
//! ```
//!
//! `exec-out` cannot allocate a pty on any adb version, so the bytes arrive
//! exactly as the device wrote them. What it costs is the remote exit code and
//! a separate stderr, and that cost is not theoretical:
//!
//! ```text
//! $ adb -s emulator-5554 exec-out "screencap -p -d 999999" > bad.png; echo $?
//! 0
//! $ xxd bad.png | head -1
//! 00000000: 4661 696c 6564 2074 6f20 7461 6b65 2074  Failed to take t
//! ```
//!
//! Eighty-four bytes of error text, exit **0**, saved as a `.png`. So every
//! capture is checked twice against the file format itself:
//!
//! - the eight-byte signature, through [`crate::adb::shell::require_magic`],
//!   which catches an error message where an image should be;
//! - the twelve-byte `IEND` trailer, through [`is_complete_png`], which catches
//!   a capture that was cut short — a signature alone says nothing about the
//!   end of the file.
//!
//! [`png_size`] then reads the width and height straight out of the `IHDR`
//! chunk, so the UI can lay out a tile before decoding anything.
//!
//! # The console screenshot, and why it is the fallback rather than the default
//!
//! `screenrecord screenshot [--display ID] <dirname>` writes a PNG on the
//! **host**. It is the only way to photograph a device whose adb transport is
//! down but whose console still answers, so it is worth having. It is not worth
//! defaulting to, for three reasons measured here:
//!
//! - **`OK` does not mean it worked.** Into a directory that does not exist it
//!   answers `OK` and writes nothing. With no argument at all it answers `OK`
//!   and drops the file in the emulator process's home directory. The only
//!   honest way to use it is to look at the directory afterwards, which is what
//!   [`pick_new_screenshot`] does.
//! - **`OK` also does not mean it has finished** — or even started. A live test
//!   of this module caught the reply arriving over the pooled TCP connection
//!   while the directory was still empty. It had been invisible from the shell,
//!   because starting an `adb` process to run `emu screenrecord screenshot`
//!   costs more time than the emulator needs to write the file. The reply is a
//!   starting gun, and `wait_for_new_screenshot` is the timer.
//! - **It picks its own filename.** `Screenshot_1787967170.png`, from the
//!   emulator's clock, not ours — so the file has to be found and renamed.
//! - **Its geometry cannot be assumed to match `screencap`.** One pair of
//!   captures came back `2424 x 1080` from the console against `1080 x 2424`
//!   from `screencap`; a later pair, taken seconds apart, agreed at
//!   `1080 x 2424`. The emulator's own `--verbose` output showed the display
//!   flipping between `ROTATION_0` and `ROTATION_270` across that period, so
//!   the honest conclusion is *not* "the console transposes" — it is that the
//!   two are separate captures of a display whose orientation moves, and the
//!   size of each image must be read from its own `IHDR` rather than assumed
//!   from the other's. Which is what [`png_size`] does.
//!
//! # The fleet capture
//!
//! Every running device at once, each on its own task, and **one device's
//! failure never removes another's picture from the set**. A fleet of twenty
//! where device seven is wedged returns nineteen screenshots and one named
//! failure, not an error. At 0.16–0.53 s per capture, measured, twenty
//! sequential captures would be up to ten seconds of skew across the set;
//! concurrently they land within one.
//!
//! Bytes are not returned for a fleet capture. Twenty screenshots at ~1.4 MB
//! become ~38 MB of base64 inside one JSON reply. The fleet path writes files
//! and returns paths; the single-device path returns bytes because the UI needs
//! them on screen immediately.

use super::{
  CaptureError, CaptureErrorKind, CaptureResult, CaptureTarget, NamePlan, default_screenshot_dir,
  ensure_dir, file_name, now_label, png_data_url, resolve_device, resolve_dir, unique_path_on_disk,
};
use crate::adb::serial::Serial;
use crate::adb::shell::{self, PNG_MAGIC, Quoting};
use crate::adb::{Adb, AdbError};
use crate::console::{Verb, pool};
use crate::device::DeviceStore;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// `screencap -p` only ever produces PNG.
pub const SCREENSHOT_EXTENSION: &str = "png";

/// The last twelve bytes of every well-formed PNG: a zero-length `IEND` chunk
/// and its fixed CRC. Verified byte for byte against real captures from both
/// `screencap` and the emulator console.
pub const PNG_IEND: &[u8] = &[
  0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
];

/// A screenshot is one round trip and a megabyte or two; it should never take
/// this long. Well short of [`crate::adb::SHELL_TIMEOUT`] so a wedged device
/// does not hold a fleet capture open for a minute.
pub const SCREENSHOT_TIMEOUT: Duration = Duration::from_secs(30);

/// How long the console is given to write a PNG and answer.
pub const CONSOLE_SCREENSHOT_TIMEOUT: Duration = Duration::from_secs(20);

/// How long to keep looking for the file after the console has said `OK`.
///
/// **The `OK` arrives before the file exists.** This was found by a live test,
/// not by reading: over the pooled TCP connection the reply came back and the
/// directory was still empty, and the PNG landed a moment later. It had been
/// invisible through `adb -s … emu screenrecord screenshot`, because starting
/// an `adb` process costs more time than the emulator needs to write the file.
/// So the reply is a starting gun, not a receipt, and this is how long the
/// starter waits.
pub const CONSOLE_WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// How often the directory is re-read while waiting for that file.
const CONSOLE_WRITE_POLL: Duration = Duration::from_millis(40);

/// Why a `screencap` did not produce a picture.
///
/// A small dedicated error rather than either caller's own, because there are
/// two callers with two error types — [`crate::capture`]'s `CaptureError` and
/// [`crate::stream`]'s `StreamError` — and the point of [`screencap`] is that
/// exactly one place knows how to ask a device for a picture and how to tell
/// whether it got one. Each caller maps this into its own vocabulary.
#[derive(Debug)]
pub enum ScreencapError {
  /// `adb` itself failed: no transport, a timeout, a rejected serial.
  Adb(AdbError),
  /// The payload is not a PNG. `exec-out` returns exit 0 whatever happened and
  /// folds the device's stderr into the payload, so this is the only failure
  /// detector there is — without it an error message gets written out as a
  /// `.png` or base64'd into a frame.
  NotAnImage(AdbError),
  /// The PNG started but never finished: a capture cut short by a dying
  /// transport keeps its signature. `bytes` is how much arrived.
  Truncated { bytes: usize },
}

impl std::fmt::Display for ScreencapError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Adb(error) | Self::NotAnImage(error) => write!(f, "{error}"),
      Self::Truncated { bytes } => write!(
        f,
        "the image stopped after {bytes} bytes with no end-of-file marker, so it is incomplete. \
         The device may have been shutting down."
      ),
    }
  }
}

/// Ask a device for one PNG and prove it is one. **The crate's only
/// `screencap`.**
///
/// Both the one-off screenshot path and the live-tile path in
/// [`crate::stream::frames`] come through here. They used to have a copy each,
/// which meant two definitions of "did this capture work" — and that check is
/// the part that must never drift, because `exec-out` reports success for a
/// failed capture.
///
/// Two checks, and both are needed:
///
/// 1. **The signature**, because `exec-out` folds the device's stderr into the
///    payload and exits 0, so `screencap: failed to take screenshot` otherwise
///    arrives as a "picture".
/// 2. **The `IEND` trailer**, because a transfer cut short still starts with a
///    valid signature and would render as a half-drawn screen rather than an
///    error.
pub async fn screencap(
  adb: &Adb,
  serial: &Serial,
  display_id: Option<u64>,
) -> Result<Vec<u8>, ScreencapError> {
  let args = screencap_args(display_id);
  let mut captured = shell::exec_out(adb, serial, &args, Quoting::Quoted, SCREENSHOT_TIMEOUT)
    .await
    .map_err(ScreencapError::Adb)?;
  let skipped = leading_text_len(&captured.stdout);
  if skipped > 0 {
    log::debug!(
      "screencap wrote text before the picture: {}",
      String::from_utf8_lossy(&captured.stdout[..skipped]).trim()
    );
    captured.stdout.drain(..skipped);
  }

  shell::require_magic(&captured, PNG_MAGIC, "screenshot").map_err(ScreencapError::NotAnImage)?;

  if !is_complete_png(&captured.stdout) {
    return Err(ScreencapError::Truncated {
      bytes: captured.stdout.len(),
    });
  }
  Ok(captured.stdout)
}

/// How far into a payload the PNG signature may start.
const MAX_LEADING_TEXT: usize = 4096;

/// The length of the text in front of the PNG signature, or 0. Pure.
///
/// With two or more displays and no `-d`, `screencap` warns on stderr
/// ("Multiple displays were found, but no display id was specified!") and
/// then writes the picture. `exec-out` puts the warning in front of the PNG,
/// so the signature check failed on every such device. Only printable text is
/// skipped: binary bytes in front of a signature are not a warning.
pub fn leading_text_len(bytes: &[u8]) -> usize {
  if bytes.starts_with(PNG_MAGIC) {
    return 0;
  }
  let window = &bytes[..bytes.len().min(MAX_LEADING_TEXT + PNG_MAGIC.len())];
  let Some(at) = window
    .windows(PNG_MAGIC.len())
    .position(|candidate| candidate == PNG_MAGIC)
  else {
    return 0;
  };
  let text = &bytes[..at];
  if text
    .iter()
    .all(|byte| byte.is_ascii_graphic() || byte.is_ascii_whitespace())
  {
    at
  } else {
    0
  }
}

/// Which path took the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScreenshotSource {
  /// `adb exec-out screencap -p`. The default, and the only one whose result
  /// can be validated as it arrives.
  #[default]
  Adb,
  /// The emulator console's `screenrecord screenshot`. For a device whose adb
  /// transport is down but whose console still answers.
  Console,
}

/// What to capture, and where to put it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScreenshotOptions {
  pub source: ScreenshotSource,
  /// The physical display id, from `dumpsys SurfaceFlinger --display-id`.
  /// `None` is the primary display. Measured: an id that does not exist gives
  /// `Failed to take take screenshot. Display Id '999999' is not supported`
  /// **on stdout with exit 0**, which the signature check turns into a real
  /// error.
  pub display_id: Option<u64>,
  /// Absolute path of the folder to write into. `None` uses
  /// [`super::default_screenshot_dir`].
  pub directory: Option<String>,
  /// Write the PNG to disk. On for the fleet, and for anything the user wants
  /// to keep.
  pub save: bool,
  /// Include the image inline as a `data:` URL, for showing it immediately.
  /// Never set for a fleet capture: twenty of them is tens of megabytes of
  /// JSON.
  pub inline: bool,
  /// Include a small copy as a `data:` URL, for lists and frames. Cheap
  /// enough for a fleet.
  pub thumbnail: bool,
}

impl ScreenshotOptions {
  /// What a single "take a screenshot" button should do: save it, and hand it
  /// back for display.
  pub fn saved_and_shown() -> Self {
    Self {
      save: true,
      inline: true,
      ..Self::default()
    }
  }
}

/// One captured screenshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Screenshot {
  pub device_id: String,
  pub device_label: String,
  pub serial: String,
  pub source: ScreenshotSource,
  /// Local time, in [`super::TIMESTAMP_FORMAT`]. The same stamp the filename
  /// carries, so the two can never disagree.
  pub captured_at: String,
  pub bytes: u64,
  /// From the PNG's own `IHDR`, so it costs no decoding.
  pub width: Option<u32>,
  pub height: Option<u32>,
  /// Where it was written. `None` when the caller did not ask to save it.
  pub path: Option<String>,
  /// `data:image/png;base64,…`, when the caller asked for it inline.
  pub data_url: Option<String>,
  /// A copy at most [`super::thumbnail::MAX_EDGE`] pixels on its longest
  /// side, when the caller asked for one.
  pub thumbnail_url: Option<String>,
}

/// A device that could not be photographed, kept beside the ones that could.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotFailure {
  pub device_id: String,
  pub device_label: String,
  pub error: CaptureError,
}

/// The result of photographing a fleet: every device accounted for, either in
/// `shots` or in `failures`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetScreenshot {
  /// The folder everything was written into.
  pub directory: String,
  /// The one timestamp shared by every file in the set, so a fleet capture is
  /// obvious as a set on disk.
  pub captured_at: String,
  pub shots: Vec<Screenshot>,
  pub failures: Vec<ScreenshotFailure>,
  /// How many devices were asked. `shots.len() + failures.len()`, stated so a
  /// caller does not have to add up to find out whether anything ran.
  pub attempted: usize,
}

// ---------------------------------------------------------------------------
// Pure: argv, and reading a PNG's own header
// ---------------------------------------------------------------------------

/// Build the device command line for a screenshot. Pure.
///
/// `-p` is what makes it a PNG rather than the raw framebuffer dump `screencap`
/// writes by default. `-d` comes from `screencap`'s own usage text:
/// `screencap [-ahp] [-d display-id] [FILENAME]`.
pub fn screencap_args(display_id: Option<u64>) -> Vec<String> {
  let mut args = vec!["screencap".to_string(), "-p".to_string()];
  if let Some(display) = display_id {
    args.push("-d".to_string());
    args.push(display.to_string());
  }
  args
}

/// A PNG's pixel dimensions, straight out of `IHDR`. Pure.
///
/// The layout is fixed by the specification: an eight-byte signature, then a
/// chunk length of 13, the type `IHDR`, then width and height as big-endian
/// `u32`s. Confirmed against real captures from both `screencap` and the
/// console.
pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
  if bytes.len() < 24 || !bytes.starts_with(PNG_MAGIC) {
    return None;
  }
  // The first chunk of a PNG must be `IHDR`, and its declared length must be
  // 13. Checking the length as well as the name is what stops a payload that
  // merely contains those four letters in the right place from being measured.
  if u32::from_be_bytes(bytes[8..12].try_into().ok()?) != 13 || &bytes[12..16] != b"IHDR" {
    return None;
  }
  let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
  let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
  // A zero dimension is not a picture; the header is corrupt or this is not
  // really a PNG despite the signature.
  if width == 0 || height == 0 {
    return None;
  }
  Some((width, height))
}

/// True when the payload is a whole PNG. Pure.
///
/// **Both ends are checked, and both are needed.** The signature and header say
/// the transfer started right; only the `IEND` chunk says it finished. A
/// capture cut short by a dying transport keeps its signature and would
/// otherwise be written out and opened as a broken image later, or drawn as the
/// top half of a screen in a live tile.
///
/// The header half matters on its own too: `exec-out` folds the device's stderr
/// into the payload, so a failure message with twelve unlucky trailing bytes
/// must not pass as a picture.
pub fn is_complete_png(bytes: &[u8]) -> bool {
  png_size(bytes).is_some() && bytes.ends_with(PNG_IEND)
}

/// Which file in a directory is the one the console just wrote. Pure.
///
/// The console names the file itself (`Screenshot_1787967170.png`) and answers
/// `OK` whether or not it wrote anything, so the only way to find the result is
/// to compare the directory before and after. A file that was already there is
/// not the new one, and if nothing appeared the capture did not happen however
/// cheerful the reply was.
pub fn pick_new_screenshot(before: &[String], after: &[String]) -> Option<String> {
  let mut fresh: Vec<&String> = after
    .iter()
    .filter(|name| !before.contains(*name))
    .collect();
  // More than one can appear when `--display` is not given on a multi-display
  // emulator. Sorting makes the choice deterministic rather than dependent on
  // the order the filesystem happened to list them in.
  fresh.sort();
  fresh.last().map(|name| (*name).to_string())
}

/// Wait for the console to actually write its PNG, and to finish writing it.
///
/// Two separate waits, because the console gives no signal for either:
///
/// 1. **The file appearing.** The `OK` comes back first; over the pooled TCP
///    connection there is measurably nothing on disk yet when it does.
/// 2. **The file being complete.** A PNG is only whole once its `IEND` chunk is
///    there, so the same trailer check that validates an `adb` capture is used
///    here as the "finished writing" signal. Reading at the wrong moment yields
///    a valid signature and a truncated image, which is the worst of both.
async fn wait_for_new_screenshot(dir: &Path, before: &[String]) -> Option<String> {
  let deadline = tokio::time::Instant::now() + CONSOLE_WRITE_TIMEOUT;
  let mut seen: Option<String> = None;
  while tokio::time::Instant::now() < deadline {
    if seen.is_none() {
      seen = pick_new_screenshot(before, &png_names(dir));
    }
    if let Some(name) = &seen {
      let path = dir.join(name);
      if std::fs::read(&path).is_ok_and(|bytes| is_complete_png(&bytes)) {
        return seen;
      }
    }
    tokio::time::sleep(CONSOLE_WRITE_POLL).await;
  }
  // Out of time. A file that appeared but never finished is still worth
  // returning: the caller's own completeness check turns it into an error that
  // names the file, which is more use than "nothing appeared".
  seen
}

/// Every `.png` in a directory, by filename. Used either side of a console
/// screenshot.
fn png_names(dir: &Path) -> Vec<String> {
  let Ok(entries) = std::fs::read_dir(dir) else {
    return Vec::new();
  };
  entries
    .flatten()
    .filter_map(|entry| {
      let name = entry.file_name().to_string_lossy().into_owned();
      name.to_ascii_lowercase().ends_with(".png").then_some(name)
    })
    .collect()
}

// ---------------------------------------------------------------------------
// Capturing
// ---------------------------------------------------------------------------

/// The raw PNG bytes for one device, validated as a PNG.
pub async fn capture_bytes(
  target: &CaptureTarget,
  options: &ScreenshotOptions,
) -> CaptureResult<Vec<u8>> {
  match options.source {
    ScreenshotSource::Adb => capture_via_adb(target, options.display_id).await,
    ScreenshotSource::Console => capture_via_console(target, options).await,
  }
}

async fn capture_via_adb(
  target: &CaptureTarget,
  display_id: Option<u64>,
) -> CaptureResult<Vec<u8>> {
  screencap(&target.adb, &target.serial, display_id)
    .await
    .map_err(|error| match error {
      ScreencapError::Adb(e) | ScreencapError::NotAnImage(e) => {
        CaptureError::from_adb(&target.label, "take a screenshot", e)
      }
      truncated @ ScreencapError::Truncated { .. } => CaptureError::detailed(
        CaptureErrorKind::Refused,
        &target.label,
        "take a screenshot",
        truncated.to_string(),
      ),
    })
}

/// The console fallback, with the directory comparison its `OK` makes
/// necessary.
///
/// The PNG is written into a scratch directory of our own rather than the
/// user's, then read back and deleted. That keeps the emulator's own filename
/// out of the user's folder and means a failed capture leaves nothing behind.
///
/// The directory is new for every capture and lives in EmuFleet's per-user
/// cache, not in the system temporary directory. The old name,
/// `$TMPDIR/emufleet-console-shot-<pid>-<port>`, was predictable, and on Linux
/// `/tmp` is shared: another local user could create it first and then read
/// every console screenshot, or plant a PNG for this app to return. Its path
/// also goes onto the console line, where the verb validator rejects spaces
/// and control characters, so it cannot inject a second console command.
async fn capture_via_console(
  target: &CaptureTarget,
  options: &ScreenshotOptions,
) -> CaptureResult<Vec<u8>> {
  let scratch = console_scratch_dir(&crate::paths::cache_dir(), target.console.port);
  ensure_dir(&target.label, "take a screenshot", &scratch)?;
  let result = capture_into_scratch(target, options, &scratch).await;
  let _ = std::fs::remove_dir_all(&scratch);
  result
}

/// A scratch directory no other capture, process or user can predict.
fn console_scratch_dir(cache_root: &Path, console_port: u16) -> PathBuf {
  cache_root
    .join("console-shots")
    .join(format!("{console_port}-{}", uuid::Uuid::new_v4().simple()))
}

async fn capture_into_scratch(
  target: &CaptureTarget,
  options: &ScreenshotOptions,
  scratch: &Path,
) -> CaptureResult<Vec<u8>> {
  let before = png_names(scratch);
  let Some(directory) = scratch.to_str() else {
    return Err(CaptureError::detailed(
      CaptureErrorKind::Refused,
      &target.label,
      "take a screenshot through the emulator console",
      format!(
        "{} is not valid UTF-8, so it cannot be put on a console line.",
        scratch.display()
      ),
    ));
  };

  let verb = Verb::ScreenrecordScreenshot {
    directory: directory.to_string(),
    display: super::console_display(options.display_id)?,
  };
  pool()
    .execute_with(&target.console, &verb, CONSOLE_SCREENSHOT_TIMEOUT)
    .await
    .map_err(|e| CaptureError::from_console(&target.label, "take a screenshot", e))?;

  let Some(name) = wait_for_new_screenshot(scratch, &before).await else {
    // Two failures land here and they read the same from outside. The console
    // answers `OK` for a directory that does not exist and for no argument at
    // all, both measured; and it answers `OK` before it has written anything,
    // which is why this waited rather than looked once.
    return Err(CaptureError::detailed(
      CaptureErrorKind::Refused,
      &target.label,
      "take a screenshot through the emulator console",
      format!(
        "the console answered OK but no image appeared in {} within {} seconds. Its OK only means \
         the command was accepted, not that a screenshot was taken.",
        scratch.display(),
        CONSOLE_WRITE_TIMEOUT.as_secs()
      ),
    ));
  };

  let written = scratch.join(&name);
  let bytes = std::fs::read(&written)
    .map_err(|e| CaptureError::io(&target.label, "read the console's screenshot", &written, &e))?;

  if !bytes.starts_with(PNG_MAGIC) || !is_complete_png(&bytes) {
    return Err(CaptureError::detailed(
      CaptureErrorKind::Refused,
      &target.label,
      "take a screenshot through the emulator console",
      format!("{name} is not a complete PNG ({} bytes).", bytes.len()),
    ));
  }
  Ok(bytes)
}

/// Take one screenshot, and do whatever the options asked with it.
pub async fn take(
  target: &CaptureTarget,
  options: &ScreenshotOptions,
) -> CaptureResult<Screenshot> {
  let stamp = now_label();
  take_at(target, options, &stamp).await
}

/// [`take`], with the timestamp supplied.
///
/// The fleet path reads the clock once and passes the same stamp to every
/// device, so one capture of twenty phones is one named set on disk rather than
/// twenty files scattered across a second boundary.
pub async fn take_at(
  target: &CaptureTarget,
  options: &ScreenshotOptions,
  stamp: &str,
) -> CaptureResult<Screenshot> {
  let bytes = capture_bytes(target, options).await?;
  let (width, height) = match png_size(&bytes) {
    Some((w, h)) => (Some(w), Some(h)),
    None => (None, None),
  };

  let path = if options.save {
    Some(save(target, options, &bytes, stamp)?)
  } else {
    None
  };
  let (bytes, thumbnail_url) = if options.thumbnail {
    // Decoding a full-size PNG takes tens of milliseconds; off the runtime.
    tauri::async_runtime::spawn_blocking(move || {
      let thumbnail = super::thumbnail::thumbnail_data_url(&bytes);
      (bytes, thumbnail)
    })
    .await
    .map_err(|_| {
      CaptureError::rejected("The screenshot task stopped before it finished.".to_string())
    })?
  } else {
    (bytes, None)
  };

  Ok(Screenshot {
    device_id: target.id.clone(),
    device_label: target.label.clone(),
    serial: target.serial.as_str().to_string(),
    source: options.source,
    captured_at: stamp.to_string(),
    bytes: bytes.len() as u64,
    width,
    height,
    path: path.as_ref().map(|p| p.to_string_lossy().into_owned()),
    data_url: options.inline.then(|| png_data_url(&bytes)),
    thumbnail_url,
  })
}

/// Write the PNG where the caller asked, without ever overwriting.
fn save(
  target: &CaptureTarget,
  options: &ScreenshotOptions,
  bytes: &[u8],
  stamp: &str,
) -> CaptureResult<PathBuf> {
  let dir = resolve_dir(options.directory.as_deref(), default_screenshot_dir())?;
  ensure_dir(&target.label, "save the screenshot", &dir)?;
  let name = file_name(&NamePlan {
    device: &target.label,
    stamp,
    suffix: None,
    extension: SCREENSHOT_EXTENSION,
  });
  let stem = name
    .strip_suffix(&format!(".{SCREENSHOT_EXTENSION}"))
    .unwrap_or(&name);
  let path = unique_path_on_disk(&dir, stem, SCREENSHOT_EXTENSION);
  std::fs::write(&path, bytes)
    .map_err(|e| CaptureError::io(&target.label, "save the screenshot", &path, &e))?;
  Ok(path)
}

/// Photograph every device asked for, concurrently.
///
/// `ids` names a subset; `None` means every device the catalog has running.
/// A device that fails ends up in `failures` with its own sentence — it never
/// removes another device's picture from the set, which is the whole point of
/// capturing a fleet in one action.
pub async fn fleet(
  devices: &DeviceStore,
  ids: Option<&[String]>,
  options: &ScreenshotOptions,
) -> CaptureResult<FleetScreenshot> {
  let wanted: Vec<crate::device::Device> = devices
    .list()
    .into_iter()
    .filter(|device| match ids {
      Some(ids) => ids.iter().any(|id| id == &device.id),
      None => device.status.is_active() && device.port != 0,
    })
    .collect();

  if wanted.is_empty() {
    return Err(CaptureError::new(
      CaptureErrorKind::NotRunning,
      "No devices are running, so there is nothing to photograph.".to_string(),
    ));
  }

  // One clock reading for the whole set, and one directory decision, both made
  // before anything is spawned. Twenty files named from twenty separate clock
  // reads would straddle a second boundary and stop looking like one capture.
  let stamp = now_label();
  let dir = resolve_dir(options.directory.as_deref(), default_screenshot_dir())?;
  let mut per_device = options.clone();
  per_device.directory = Some(dir.to_string_lossy().into_owned());
  per_device.save = true;
  // Never inline for a fleet: twenty screenshots at ~1.4 MB each become tens of
  // megabytes of base64 in one IPC reply.
  per_device.inline = false;
  ensure_dir("the fleet", "save the screenshots", &dir)?;

  let futures = wanted.into_iter().map(|device| {
    let options = per_device.clone();
    let stamp = stamp.clone();
    async move {
      let id = device.id.clone();
      let label = device.display_name.clone();
      let result = match resolve_device(&device).await {
        Ok(target) => take_at(&target, &options, &stamp).await,
        Err(error) => Err(error),
      };
      (id, label, result)
    }
  });

  let outcomes = futures_util::future::join_all(futures).await;
  let attempted = outcomes.len();
  let mut shots = Vec::new();
  let mut failures = Vec::new();
  for (device_id, device_label, result) in outcomes {
    match result {
      Ok(shot) => shots.push(shot),
      Err(error) => failures.push(ScreenshotFailure {
        device_id,
        device_label,
        error,
      }),
    }
  }
  // Stable order, so the UI does not reshuffle its tiles on every capture.
  shots.sort_by(|a, b| a.device_label.cmp(&b.device_label));
  failures.sort_by(|a, b| a.device_label.cmp(&b.device_label));

  Ok(FleetScreenshot {
    directory: dir.to_string_lossy().into_owned(),
    captured_at: stamp,
    shots,
    failures,
    attempted,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  /// A minimal but structurally real PNG: signature, an IHDR carrying the
  /// dimensions, and the IEND trailer.
  fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = PNG_MAGIC.to_vec();
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
    bytes.extend_from_slice(&[0u8; 4]);
    bytes.extend_from_slice(PNG_IEND);
    bytes
  }

  // -- argv ----------------------------------------------------------------

  #[test]
  fn a_warning_in_front_of_the_picture_is_skipped() {
    let picture = png(4, 8);
    let mut payload =
      b"[Warning] Multiple displays were found, but no display id was specified!\n".to_vec();
    let warning = payload.len();
    payload.extend_from_slice(&picture);
    assert_eq!(leading_text_len(&payload), warning);
    assert_eq!(leading_text_len(&picture), 0);
    // Binary bytes in front of a signature are not a warning.
    let mut binary = vec![0u8, 1, 2, 3];
    binary.extend_from_slice(&picture);
    assert_eq!(leading_text_len(&binary), 0);
    // An error with no picture at all stays an error.
    assert_eq!(leading_text_len(b"screencap: failed to take screenshot"), 0);
  }

  /// `-p` is what makes it a PNG. Without it `screencap` writes a raw
  /// framebuffer dump, which is not an image file at all.
  #[test]
  fn a_screenshot_command_always_asks_for_png() {
    assert_eq!(screencap_args(None), vec!["screencap", "-p"]);
  }

  /// `screencap [-ahp] [-d display-id] [FILENAME]`, from its own usage text.
  #[test]
  fn a_display_id_becomes_the_dash_d_flag() {
    assert_eq!(
      screencap_args(Some(4619827259835644672)),
      vec!["screencap", "-p", "-d", "4619827259835644672"]
    );
  }

  /// The id is a 64-bit SurfaceFlinger display id — `dumpsys SurfaceFlinger
  /// --display-id` answers `Display 4619827259835644672` on this emulator — so
  /// it must not be narrowed on the way through.
  #[test]
  fn a_full_width_display_id_survives_intact() {
    let args = screencap_args(Some(u64::MAX));
    assert_eq!(args[3], "18446744073709551615");
  }

  // -- reading the PNG header ---------------------------------------------

  /// The real numbers from a real capture: `00 00 04 38 00 00 09 78` in the
  /// IHDR of `exec-out screencap -p` on this emulator.
  #[test]
  fn the_size_comes_out_of_the_ihdr_chunk() {
    assert_eq!(png_size(&png(1080, 2424)), Some((1080, 2424)));
    assert_eq!(png_size(&png(2424, 1080)), Some((2424, 1080)));
  }

  /// The two sources were seen disagreeing — `2424 x 1080` from the console
  /// against `screencap`'s `1080 x 2424` on one pair, agreeing on a later pair,
  /// with the emulator's own `--verbose` reporting the display rotating in
  /// between. Neither shape is assumed from the other; each is read from its
  /// own header, which is exactly what makes a disagreement harmless.
  #[test]
  fn the_two_sources_can_disagree_about_orientation_and_both_are_read_honestly() {
    let from_adb = png_size(&png(1080, 2424)).expect("adb");
    let from_console = png_size(&png(2424, 1080)).expect("console");
    assert_ne!(from_adb, from_console);
    assert_eq!((from_adb.1, from_adb.0), from_console);
  }

  #[test]
  fn a_payload_that_is_not_a_png_has_no_size() {
    assert_eq!(png_size(b"Failed to take take screenshot."), None);
    assert_eq!(png_size(b""), None);
    assert_eq!(png_size(PNG_MAGIC), None, "a signature alone has no header");
  }

  #[test]
  fn a_zero_dimension_header_is_refused_rather_than_reported() {
    assert_eq!(png_size(&png(0, 2424)), None);
    assert_eq!(png_size(&png(1080, 0)), None);
  }

  /// A chunk that is not IHDR where IHDR must be means this is not a PNG,
  /// signature or no signature.
  #[test]
  fn a_wrong_first_chunk_is_refused() {
    let mut bytes = png(100, 100);
    bytes[12..16].copy_from_slice(b"IDAT");
    assert_eq!(png_size(&bytes), None);
  }

  // -- completeness --------------------------------------------------------

  /// The trailer is what says the transfer finished. A capture cut short keeps
  /// its signature and would otherwise be saved as a broken image.
  #[test]
  fn a_truncated_capture_is_caught_by_the_missing_trailer() {
    let whole = png(1080, 2424);
    assert!(is_complete_png(&whole));

    let cut = &whole[..whole.len() - 4];
    assert!(cut.starts_with(PNG_MAGIC), "the signature still passes");
    assert!(!is_complete_png(cut), "but the missing IEND must catch it");
  }

  #[test]
  fn the_iend_constant_is_the_real_one() {
    // Captured from both `screencap` and the console:
    // 0000 0000 4945 4e44 ae42 6082
    assert_eq!(PNG_IEND, b"\x00\x00\x00\x00IEND\xae\x42\x60\x82");
    assert_eq!(PNG_IEND.len(), 12);
  }

  #[test]
  fn a_signature_glued_to_a_trailer_is_not_a_complete_image() {
    let mut bytes = PNG_MAGIC.to_vec();
    bytes.extend_from_slice(PNG_IEND);
    assert!(
      !is_complete_png(&bytes),
      "there has to be something between the two"
    );
  }

  #[test]
  fn an_error_message_never_passes_as_a_complete_png() {
    assert!(!is_complete_png(
      b"Failed to take take screenshot. Display Id '999999' is not supported"
    ));
    assert!(!is_complete_png(b""));
  }

  // -- the console's directory comparison ----------------------------------

  /// The console names the file itself and answers OK regardless, so the only
  /// way to find the result is to look at the directory.
  #[test]
  fn the_new_file_is_the_one_that_was_not_there_before() {
    let before = vec!["Screenshot_1787967000.png".to_string()];
    let after = vec![
      "Screenshot_1787967000.png".to_string(),
      "Screenshot_1787967170.png".to_string(),
    ];
    assert_eq!(
      pick_new_screenshot(&before, &after),
      Some("Screenshot_1787967170.png".to_string())
    );
  }

  /// Measured: `screenrecord screenshot <missing-dir>` answers `OK` and writes
  /// nothing, and with no argument at all it answers `OK` and writes into the
  /// emulator's home directory. Both look like this.
  #[test]
  fn an_ok_that_wrote_nothing_yields_nothing() {
    let same = vec!["Screenshot_1787967000.png".to_string()];
    assert_eq!(pick_new_screenshot(&same, &same), None);
    assert_eq!(pick_new_screenshot(&[], &[]), None);
  }

  /// A multi-display emulator can drop more than one file. The choice has to be
  /// deterministic rather than whatever order the filesystem listed them in.
  #[test]
  fn several_new_files_resolve_to_one_deterministic_choice() {
    let after = vec![
      "Screenshot_1787967171.png".to_string(),
      "Screenshot_1787967170.png".to_string(),
    ];
    let first = pick_new_screenshot(&[], &after);
    let mut reversed = after.clone();
    reversed.reverse();
    assert_eq!(first, pick_new_screenshot(&[], &reversed));
    assert_eq!(first, Some("Screenshot_1787967171.png".to_string()));
  }

  #[test]
  fn a_file_that_was_already_there_is_never_mistaken_for_the_new_one() {
    let before = vec!["old.png".to_string(), "older.png".to_string()];
    assert_eq!(pick_new_screenshot(&before, &before.clone()), None);
  }

  /// The regression test for the bug a live run caught: the console's `OK`
  /// arrives before the file does, so looking once finds nothing and reports a
  /// capture that in fact succeeded a moment later.
  #[test]
  fn a_file_that_appears_after_the_ok_is_still_found() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("Screenshot_1787969356.png");
    let writer = std::thread::spawn(move || {
      std::thread::sleep(std::time::Duration::from_millis(250));
      std::fs::write(&path, png(1080, 2424)).expect("write");
    });
    let found = tauri::async_runtime::block_on(wait_for_new_screenshot(dir.path(), &[]));
    writer.join().expect("writer");
    assert_eq!(found, Some("Screenshot_1787969356.png".to_string()));
  }

  /// And the second half of the same problem: a file that exists but is only
  /// half written must not be read as a screenshot.
  #[test]
  fn a_half_written_file_is_not_accepted_until_its_trailer_arrives() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("Screenshot_1787969357.png");
    let whole = png(1080, 2424);
    std::fs::write(&path, &whole[..whole.len() - 6]).expect("partial write");

    let finisher = {
      let path = path.clone();
      let whole = whole.clone();
      std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(250));
        std::fs::write(&path, &whole).expect("finish");
      })
    };
    let found = tauri::async_runtime::block_on(wait_for_new_screenshot(dir.path(), &[]));
    finisher.join().expect("finisher");
    assert_eq!(found, Some("Screenshot_1787969357.png".to_string()));
    assert!(
      is_complete_png(&std::fs::read(&path).expect("read")),
      "it must only be returned once the whole file is there"
    );
  }

  /// Nothing ever appearing is the real "the console lied" case, and it has to
  /// end rather than wait for ever.
  #[test]
  fn nothing_appearing_gives_up_instead_of_waiting_for_ever() {
    let dir = tempfile::tempdir().expect("tempdir");
    // The deadline is 10 s in production; this asserts termination, not speed,
    // so it uses the real constant and simply checks it does end.
    let started = std::time::Instant::now();
    let found = tauri::async_runtime::block_on(wait_for_new_screenshot(dir.path(), &[]));
    assert_eq!(found, None);
    assert!(
      started.elapsed() < CONSOLE_WRITE_TIMEOUT + std::time::Duration::from_secs(5),
      "took {:?}",
      started.elapsed()
    );
  }

  // -- options -------------------------------------------------------------

  #[test]
  fn the_default_source_is_the_one_whose_result_can_be_checked() {
    assert_eq!(ScreenshotOptions::default().source, ScreenshotSource::Adb);
    assert!(!ScreenshotOptions::default().save);
    assert!(!ScreenshotOptions::default().inline);
  }

  #[test]
  fn the_take_a_screenshot_preset_both_saves_and_shows() {
    let options = ScreenshotOptions::saved_and_shown();
    assert!(options.save);
    assert!(options.inline);
    assert_eq!(options.source, ScreenshotSource::Adb);
  }

  /// The frontend sends an optional object with camelCase keys.
  #[test]
  fn the_options_the_frontend_sends_deserialise() {
    let options: ScreenshotOptions = serde_json::from_str(
      r#"{"source":"console","displayId":0,"directory":"/tmp/x","save":true,"inline":false}"#,
    )
    .expect("parse");
    assert_eq!(options.source, ScreenshotSource::Console);
    assert_eq!(options.display_id, Some(0));
    assert_eq!(options.directory.as_deref(), Some("/tmp/x"));
    assert!(options.save);

    let empty: ScreenshotOptions = serde_json::from_str("{}").expect("parse");
    assert_eq!(empty, ScreenshotOptions::default());
  }

  #[test]
  fn a_screenshot_serialises_with_the_keys_the_ui_reads() {
    let json = serde_json::to_value(Screenshot {
      device_id: "a".to_string(),
      device_label: "My Pixel".to_string(),
      serial: "emulator-5554".to_string(),
      source: ScreenshotSource::Adb,
      captured_at: "20260829-053512".to_string(),
      bytes: 144323,
      width: Some(1080),
      height: Some(2424),
      path: Some("/out/My-Pixel-20260829-053512.png".to_string()),
      data_url: None,
      thumbnail_url: None,
    })
    .expect("serialize");
    assert_eq!(json["deviceLabel"], "My Pixel");
    assert_eq!(json["capturedAt"], "20260829-053512");
    assert_eq!(json["width"], 1080);
    assert_eq!(json["source"], "adb");
    assert!(json["dataUrl"].is_null());
  }

  /// One device failing must not cost the others their pictures, so a failure
  /// is a value in the set rather than an error out of the call.
  #[test]
  fn a_fleet_result_keeps_failures_beside_the_pictures() {
    let json = serde_json::to_value(FleetScreenshot {
      directory: "/out".to_string(),
      captured_at: "20260829-053512".to_string(),
      shots: Vec::new(),
      failures: vec![ScreenshotFailure {
        device_id: "b".to_string(),
        device_label: "Wedged Pixel".to_string(),
        error: CaptureError::new(CaptureErrorKind::Timeout, "no answer in 30s"),
      }],
      attempted: 1,
    })
    .expect("serialize");
    assert_eq!(json["failures"][0]["deviceLabel"], "Wedged Pixel");
    assert_eq!(json["failures"][0]["error"]["kind"], "timeout");
    assert_eq!(json["attempted"], 1);
  }

  #[test]
  fn every_console_capture_gets_its_own_unpredictable_scratch_dir() {
    let cache = Path::new("/home/u/.cache/emufleet");
    let first = console_scratch_dir(cache, 5554);
    let second = console_scratch_dir(cache, 5554);
    assert_ne!(
      first, second,
      "a predictable name can be pre-created by someone else"
    );
    assert!(first.starts_with(cache.join("console-shots")));
    assert!(!first.starts_with(std::env::temp_dir()));
    let leaf = first.file_name().and_then(|n| n.to_str()).expect("leaf");
    assert!(leaf.starts_with("5554-"));
    assert!(!leaf.chars().any(char::is_whitespace));
    // The console line it ends up on must pass the verb validator.
    let verb = Verb::ScreenrecordScreenshot {
      directory: first.to_str().expect("utf-8").to_string(),
      display: None,
    };
    assert!(verb.validate().is_ok());
  }
}
