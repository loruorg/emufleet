//! Screen recording, on either of the two engines an emulator actually has.
//!
//! # The 180-second limit is not what it used to be
//!
//! The received rule is that `adb shell screenrecord` has a hard 180-second
//! ceiling. On this machine, against a live Pixel_9a running Android 16 (API
//! 36), that is **no longer true**, and the binary says so itself. Verbatim from
//! `adb -s emulator-5554 shell screenrecord --help`:
//!
//! ```text
//! Android screenrecord v1.4.  Records the device's display to a .mp4 file.
//!
//! Options:
//! --size WIDTHxHEIGHT
//!     Set the video size, e.g. "1280x720".  Default is the device's main
//!     display resolution (if supported), 1280x720 if not.  For best results,
//!     use a size supported by the AVC encoder.
//! --bit-rate RATE
//!     Set the video bit rate, in bits per second.  Value may be specified as
//!     bits or megabits, e.g. '4000000' is equivalent to '4M'.  Default 20Mbps.
//! --bugreport
//!     Add additional information, such as a timestamp overlay, that is helpful
//!     in videos captured to illustrate bugs.
//! --time-limit TIME
//!     Set the maximum recording time, in seconds.  Default is 180. Set to 0
//!     to remove the time limit.
//! --display-id ID
//!     specify the physical display ID to record. Default is the primary display.
//!     see "dumpsys SurfaceFlinger --display-id" for valid display IDs.
//! --verbose
//!     Display interesting information on stdout.
//! --version
//!     Show Android screenrecord version.
//! --help
//!     Show this message.
//!
//! Recording continues until Ctrl-C is hit or the time limit is reached.
//! ```
//!
//! and both of the values that rule out a hard cap were tried rather than
//! merely read: `--time-limit 200` and `--time-limit 0` are **accepted** and
//! start recording, where the old build refused anything outside `[1,180]`.
//!
//! Older builds really did enforce it. `--output-format`, which the flag is
//! sometimes paired with, is **not in this version's help at all** — and yet
//! `--output-format=h264` was accepted and produced a file, while `--nope`
//! answered `screenrecord: unrecognized option '--nope'` and exited 2. So the
//! help text is a floor, not a contract.
//!
//! The conclusion this module is built on: **do not hard-code the limit, read
//! it.** [`parse_help`] takes `screenrecord --help` from the device in front of
//! it and decides. When the help says the limit can be removed there is one
//! invocation; when it says `Default / maximum is 180`, or when nothing can be
//! read at all, segments are chained and **the chaining is reported** rather
//! than hidden. The historic wording is handled from the AOSP source of
//! `frameworks/av/cmds/screenrecord`; there is no pre-Android-11 image on this
//! machine, so that branch is **unverified against a real old device** and is
//! marked as such in [`TimeLimit::HardCap`].
//!
//! Chaining is not free and the number is measured: a `--time-limit 3` segment
//! takes **5.0–5.8 seconds** of wall clock end to end, so each segment boundary
//! costs roughly two to three seconds of dead time while the encoder restarts
//! and the muxer finalises. That is why a single long segment is always
//! preferred when the device allows one.
//!
//! # Stopping a recording without corrupting it
//!
//! `screenrecord` writes an MP4, and an MP4 is only readable once its `moov`
//! atom has been written at the end. Killing the host-side `adb` client
//! *usually* works — the shell socket closes, the device-side process takes
//! `SIGHUP`, and the same handler that serves `SIGINT` finalises the file — but
//! it is a race, and it lost once during this work: one such file came back
//! with a `moov` atom that `ffprobe` still reported as `duration=N/A`. It also
//! truncates: a five-second recording stopped that way measured 4.04 s.
//!
//! So the stop here is deliberate rather than incidental, and the whole
//! sequence was rehearsed on the live device:
//!
//! ```text
//! $ adb -s emulator-5554 shell "pgrep -f 'rec-…-part01\.mp4'"  → 27469
//! $ adb -s emulator-5554 shell "kill -INT 27469"               → exit 0
//! …the host `adb shell` then exits 0 on its own, and stdout carries:
//!     Encoder stopping; recorded 9 frames in 3 seconds
//!     Stopping encoder and muxer
//!     Executing: /system/bin/am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE …
//! $ adb -s emulator-5554 pull …                                → 88449 bytes
//! $ ffprobe …                                                  → h264, duration=4.009389
//! ```
//!
//! It is `pgrep -f <the recording's own path>` rather than `pkill screenrecord`
//! because two recordings can run on one device at once — measured: two
//! concurrent `adb shell screenrecord` invocations both wrote their files — so a
//! name-wide `pkill` would stop somebody else's recording too.
//!
//! # The console engine
//!
//! The emulator console records as well, and differently enough to be worth
//! offering rather than hiding. Its own help:
//!
//! ```text
//! 'screenrecord start [options] <filename>'
//! Records the emulator's display to a .webm file.
//!   --size WIDTHxHEIGHT  … Default is the device's main display resolution.
//!   --bit-rate RATE      … Default 4Mbps.
//!   --time-limit TIME    … Default/maximum is 180.
//!   --fps FPS            … Default is 24 fps, maximum is 60 fps.
//!   --display DISPLAY    … Default is 0.
//! ```
//!
//! Measured differences that decide when each one is right:
//!
//! | | `adb screenrecord` | console `screenrecord` |
//! |---|---|---|
//! | container | `.mp4`, H.264 | `.webm`, VP9 **+ Vorbis audio** |
//! | writes to | the **device**, must be pulled | the **host**, directly |
//! | time limit | 180 s default, liftable on v1.4 | `Default/maximum is 180` |
//! | at once, per device | two ran concurrently | second answers `KO: Recording has already started` |
//! | frames | only on screen change (9 frames in 3 s on a still screen) | a steady 24 fps |
//! | size, 4 s | 88 KB | 3.5 MB |
//! | works on a real phone | yes | no, emulator only |
//!
//! `adb` is the default because `.mp4` travels further and works on hardware.
//! The console engine is there for the two things adb cannot do at all: capture
//! audio, and write straight to the host with no pull.
//!
//! `screenrecord webrtc` is **not** exposed. Its own help says *"Sharing will
//! happen on only one handle"*, so it cannot drive a grid of live tiles for a
//! fleet, and offering it as if it could would be a lie in the UI.

use super::{
  CaptureError, CaptureErrorKind, CaptureResult, CaptureTarget, NamePlan, default_recording_dir,
  ensure_dir, file_name, now_label, resolve_dir, unique_path_on_disk,
};
use crate::adb::serial::Serial;
use crate::adb::shell::{self, Quoting};
use crate::adb::transfer::{self, PullOptions};
use crate::adb::{Adb, QUICK_TIMEOUT};
use crate::console::verb::RecordOptions;
use crate::console::{Verb, pool};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// `screenrecord`'s own documented default, and the historic hard maximum.
pub const DEFAULT_TIME_LIMIT_SECONDS: u32 = 180;

/// Longest single invocation used for a recording with no end time.
///
/// Even where the device would accept `--time-limit 0`, each invocation is
/// given a finite limit so it also has a finite deadline: a `screenrecord` that
/// wedges must end at a timeout rather than run until the app is killed. Half
/// an hour is long enough that the segment boundary is rare and short enough
/// that a wedge is noticed.
pub const OPEN_SEGMENT_SECONDS: u32 = 1800;

/// Longest recording that can be asked for in one go: four hours.
pub const MAX_TOTAL_SECONDS: u32 = 4 * 3600;

/// Slack added to a segment's own limit before the host gives up on it.
///
/// Measured: a `--time-limit 3` segment takes 5.0–5.8 s of wall clock, so the
/// fixed overhead is two to three seconds. Ninety is far past that and still
/// bounded.
pub const SEGMENT_GRACE: Duration = Duration::from_secs(90);

/// Where recordings are staged on the device before being pulled.
///
/// Created explicitly on every start: measured, a missing directory makes
/// `screenrecord` exit **1** with `Unable to open '…': No such file or
/// directory`.
pub const DEVICE_STAGING_DIR: &str = "/sdcard/emufleet";

/// How long the device is given to finish writing and finalise after `SIGINT`.
const STOP_TIMEOUT: Duration = Duration::from_secs(60);

/// How many finished recordings stay in the registry.
///
/// Enough that a user can still find this morning's files from the UI, bounded
/// so a session that records all day does not grow the map for ever.
pub const KEEP_FINISHED_RECORDINGS: usize = 50;

/// How often the stop path checks whether the recorder has finished.
///
/// A poll rather than a notification on purpose: a `Notify` fired before the
/// waiter arrives is lost, and the resulting hang would only show up on a fast
/// machine. Fifty milliseconds is nothing next to the seconds a muxer takes to
/// finalise.
const STOP_POLL: Duration = Duration::from_millis(50);

// ---------------------------------------------------------------------------
// Engines
// ---------------------------------------------------------------------------

/// Which recorder is doing the work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RecordingEngine {
  /// `adb shell screenrecord`. Writes an `.mp4` on the device; portable, silent,
  /// and works on physical hardware.
  #[default]
  Adb,
  /// The emulator console's `screenrecord start`. Writes a `.webm` with audio
  /// straight onto the host; emulator only, one at a time.
  Console,
}

impl RecordingEngine {
  /// The file extension this engine produces. `adb screenrecord` writes MP4;
  /// the console answers `KO: file must have a .webm extension` for anything
  /// else.
  pub fn extension(self) -> &'static str {
    match self {
      Self::Adb => "mp4",
      Self::Console => "webm",
    }
  }
}

/// Where an engine's file first appears.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WriteSide {
  /// On the device, so it has to be pulled.
  Device,
  /// On the host, so there is nothing to pull.
  Host,
}

/// What one engine can actually do, as measured rather than assumed.
///
/// Returned to the frontend so the UI can enable and disable controls from
/// facts instead of duplicating this knowledge in TypeScript. The strings a
/// user reads come from `capture.json`, keyed off `engine`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineFacts {
  pub engine: RecordingEngine,
  pub extension: &'static str,
  pub write_side: WriteSide,
  /// The console's webm carries a Vorbis audio track; `adb screenrecord` is
  /// silent.
  pub records_audio: bool,
  /// Two `adb screenrecord` invocations ran on one device at once; a second
  /// console `start` answers `KO: Recording has already started`.
  pub concurrent_per_device: bool,
  /// Works against a physical device, not only an emulator.
  pub works_on_hardware: bool,
  /// Bits per second, from each engine's own help.
  pub default_bit_rate: u32,
  /// A ceiling the engine imposes on one invocation, when it has a fixed one.
  /// `None` for adb, whose real answer is probed per device.
  pub max_time_limit_seconds: Option<u32>,
  pub supports_size: bool,
  pub supports_fps: bool,
  pub supports_display: bool,
  /// `--bugreport`, which overlays a timestamp. adb only.
  pub supports_overlay: bool,
}

/// Both engines, with what each one is.
pub fn engine_facts() -> Vec<EngineFacts> {
  vec![
    EngineFacts {
      engine: RecordingEngine::Adb,
      extension: "mp4",
      write_side: WriteSide::Device,
      records_audio: false,
      concurrent_per_device: true,
      works_on_hardware: true,
      // "Default 20Mbps", from screenrecord v1.4's own help.
      default_bit_rate: 20_000_000,
      max_time_limit_seconds: None,
      supports_size: true,
      supports_fps: false,
      supports_display: true,
      supports_overlay: true,
    },
    EngineFacts {
      engine: RecordingEngine::Console,
      extension: "webm",
      write_side: WriteSide::Host,
      records_audio: true,
      concurrent_per_device: false,
      works_on_hardware: false,
      // "Default 4Mbps", from the console's own help.
      default_bit_rate: 4_000_000,
      max_time_limit_seconds: Some(DEFAULT_TIME_LIMIT_SECONDS),
      supports_size: true,
      supports_fps: true,
      supports_display: true,
      supports_overlay: false,
    },
  ]
}

/// The values a new recording starts from in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingDefaults {
  pub engine: RecordingEngine,
  pub time_limit_seconds: u32,
  pub max_total_seconds: u32,
  /// What one segment of an open-ended recording lasts.
  pub open_segment_seconds: u32,
}

impl Default for RecordingDefaults {
  fn default() -> Self {
    Self {
      engine: RecordingEngine::Adb,
      time_limit_seconds: DEFAULT_TIME_LIMIT_SECONDS,
      max_total_seconds: MAX_TOTAL_SECONDS,
      open_segment_seconds: OPEN_SEGMENT_SECONDS,
    }
  }
}

/// The ceilings the UI needs to bound its own inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingLimits {
  pub max_total_seconds: u32,
  pub console_max_seconds: u32,
  pub historic_cap_seconds: u32,
}

impl Default for RecordingLimits {
  fn default() -> Self {
    Self {
      max_total_seconds: MAX_TOTAL_SECONDS,
      console_max_seconds: DEFAULT_TIME_LIMIT_SECONDS,
      historic_cap_seconds: DEFAULT_TIME_LIMIT_SECONDS,
    }
  }
}

// ---------------------------------------------------------------------------
// Pure: reading the device's own help
// ---------------------------------------------------------------------------

/// What one invocation of `screenrecord` will accept as a time limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "seconds")]
pub enum TimeLimit {
  /// The help says the limit can be removed (`Set to 0 to remove the time
  /// limit`). Verified on screenrecord v1.4: `--time-limit 0` and
  /// `--time-limit 200` are both accepted.
  Removable,
  /// The help says `Default / maximum is N`, so one invocation cannot exceed
  /// it and anything longer has to be chained.
  ///
  /// **Unverified against a real device.** The wording comes from the AOSP
  /// source of `frameworks/av/cmds/screenrecord`; there is no pre-Android-11
  /// system image on the machine this was written on. It is the safe branch
  /// either way: chaining works on every version, it just costs a seam.
  HardCap(u32),
  /// The help could not be read, or said neither. Treated as a cap, because
  /// assuming the cap costs a seam and assuming no cap loses the recording.
  Assumed(u32),
}

impl TimeLimit {
  /// The longest single invocation this allows, or `None` for no limit.
  pub fn ceiling(self) -> Option<u32> {
    match self {
      Self::Removable => None,
      Self::HardCap(n) | Self::Assumed(n) => Some(n),
    }
  }

  /// True when a recording longer than `ceiling` has to be split.
  pub fn caps_at(self, seconds: u32) -> bool {
    self.ceiling().is_some_and(|cap| seconds > cap)
  }
}

/// What a device's own `screenrecord --help` says it can do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenrecordFacts {
  /// `1.4`, from `Android screenrecord v1.4.`. `None` when the line is absent.
  pub version: Option<String>,
  pub time_limit: TimeLimit,
  /// Every long flag the help lists, in the order it lists them.
  ///
  /// A floor rather than a contract: `--output-format` is absent from v1.4's
  /// help and still accepted, measured. So a missing flag is a reason to warn,
  /// never a reason to refuse.
  pub flags: Vec<String>,
}

impl ScreenrecordFacts {
  /// What to assume when the help could not be read at all.
  pub fn unknown() -> Self {
    Self {
      version: None,
      time_limit: TimeLimit::Assumed(DEFAULT_TIME_LIMIT_SECONDS),
      flags: Vec::new(),
    }
  }

  pub fn has_flag(&self, flag: &str) -> bool {
    self.flags.iter().any(|f| f == flag)
  }
}

/// The first run of digits at or after `from`, as a `u32`. Pure.
fn first_number(text: &str) -> Option<u32> {
  let digits: String = text
    .chars()
    .skip_while(|c| !c.is_ascii_digit())
    .take_while(char::is_ascii_digit)
    .collect();
  digits.parse().ok()
}

/// Read `screenrecord --help`. Pure.
///
/// Fixtured on the verbatim v1.4 text captured from this machine's emulator and
/// on the historic wording from the AOSP source, so a change in either is a
/// failing test rather than a silently wrong plan.
pub fn parse_help(help: &str) -> ScreenrecordFacts {
  let lower = help.to_ascii_lowercase();

  let version = help
    .split("Android screenrecord v")
    .nth(1)
    .and_then(|rest| {
      let raw: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
      let trimmed = raw.trim_end_matches('.');
      (!trimmed.is_empty()).then(|| trimmed.to_string())
    });

  let flags = help
    .lines()
    .map(str::trim)
    .filter(|line| line.starts_with("--"))
    .map(|line| {
      line
        .split(|c: char| c.is_whitespace() || c == '=')
        .next()
        .unwrap_or(line)
        .to_string()
    })
    .collect();

  // v1.4, verbatim: "Default is 180. Set to 0 / to remove the time limit."
  // The sentence wraps across two lines in the real output, so the check is on
  // the whole text rather than on one line.
  let removable = lower.contains("remove the time limit");
  // Pre-Android-11, from the AOSP source: "Default / maximum is 180."
  let capped = lower
    .split("time-limit")
    .nth(1)
    .map(|rest| rest.contains("maximum is"))
    .unwrap_or(false);

  let time_limit = if removable {
    TimeLimit::Removable
  } else if capped {
    let cap = lower
      .split("maximum is")
      .nth(1)
      .and_then(first_number)
      .unwrap_or(DEFAULT_TIME_LIMIT_SECONDS);
    TimeLimit::HardCap(cap)
  } else {
    TimeLimit::Assumed(DEFAULT_TIME_LIMIT_SECONDS)
  };

  ScreenrecordFacts {
    version,
    time_limit,
    flags,
  }
}

/// The one line `--verbose` prints when a recording ends. Pure.
///
/// Captured live: `Encoder stopping; recorded 9 frames in 3 seconds`. Worth
/// surfacing because it explains the single most confusing thing about
/// `screenrecord` on an emulator — it encodes only when the screen changes, so
/// a still device produces a handful of frames for a recording that really did
/// last the whole time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EncoderSummary {
  pub frames: u32,
  pub seconds: u32,
}

/// Read the encoder summary out of `--verbose` output. Pure.
pub fn parse_encoder_summary(verbose: &str) -> Option<EncoderSummary> {
  let line = verbose
    .lines()
    .find(|line| line.contains("recorded") && line.contains("frames in"))?;
  let after = line.split("recorded").nth(1)?;
  let frames = first_number(after)?;
  let seconds = first_number(after.split("frames in").nth(1)?)?;
  Some(EncoderSummary { frames, seconds })
}

/// The geometry `--verbose` reports at the start. Pure.
///
/// Captured live: `Display is 2424x1080 @60.00fps (orientation=ROTATION_270),
/// layerStack=0`. The orientation matters: the same emulator reported
/// `1080x2424 … ROTATION_0` a minute earlier, so a recording's shape is a fact
/// about the moment it started, not about the AVD.
pub fn parse_display_line(verbose: &str) -> Option<(u32, u32)> {
  let line = verbose
    .lines()
    .find(|line| line.starts_with("Display is "))?;
  let spec = line.trim_start_matches("Display is ").split(' ').next()?;
  let (width, height) = spec.split_once('x')?;
  Some((width.parse().ok()?, height.parse().ok()?))
}

// ---------------------------------------------------------------------------
// Pure: planning the segments
// ---------------------------------------------------------------------------

/// Why a recording was split into more than one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ChainReason {
  /// One invocation covers it.
  NotChained,
  /// The device's `screenrecord` will not accept a limit that long.
  DeviceCap,
  /// There is no end time, so segments repeat until the user stops it.
  OpenEnded,
}

/// How a requested recording maps onto `screenrecord` invocations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentPlan {
  /// The `--time-limit` for each planned invocation, in order.
  pub segments: Vec<u32>,
  /// Keep starting further segments of the last length until stopped.
  pub repeat: bool,
  /// True when this will produce more than one file.
  pub chained: bool,
  pub reason: ChainReason,
  /// The ceiling that produced this plan, for the message the UI shows.
  pub segment_ceiling: Option<u32>,
}

impl SegmentPlan {
  /// Total seconds, or `None` for an open-ended recording.
  pub fn total_seconds(&self) -> Option<u32> {
    (!self.repeat).then(|| self.segments.iter().sum())
  }
}

/// Split a requested duration into invocations. Pure.
///
/// `duration` of `None` means "until the user stops it", which still produces
/// bounded segments so every invocation has a deadline of its own.
pub fn plan_segments(duration: Option<u32>, limit: TimeLimit) -> SegmentPlan {
  let ceiling = limit.ceiling();
  match duration {
    None => {
      // An open-ended recording repeats one segment. Where the device allows a
      // long one it gets a long one, so the seam is rare.
      let segment = ceiling
        .map(|cap| cap.min(OPEN_SEGMENT_SECONDS))
        .unwrap_or(OPEN_SEGMENT_SECONDS);
      SegmentPlan {
        segments: vec![segment],
        repeat: true,
        chained: true,
        reason: ChainReason::OpenEnded,
        segment_ceiling: ceiling,
      }
    }
    Some(total) => {
      let total = total.max(1);
      match ceiling {
        Some(cap) if limit.caps_at(total) => {
          let cap = cap.max(1);
          let mut segments = Vec::new();
          let mut left = total;
          while left > 0 {
            let take = left.min(cap);
            segments.push(take);
            left -= take;
          }
          SegmentPlan {
            segments,
            repeat: false,
            chained: true,
            reason: ChainReason::DeviceCap,
            segment_ceiling: Some(cap),
          }
        }
        _ => SegmentPlan {
          segments: vec![total],
          repeat: false,
          chained: false,
          reason: ChainReason::NotChained,
          segment_ceiling: ceiling,
        },
      }
    }
  }
}

// ---------------------------------------------------------------------------
// Pure: argv and the device-side lookup
// ---------------------------------------------------------------------------

/// The knobs a caller can turn.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RecordingOptions {
  /// `None` uses [`RecordingEngine::Adb`].
  pub engine: Option<RecordingEngine>,
  /// How long to record. `None` records until [`stop`] is called.
  pub duration_seconds: Option<u32>,
  pub width: Option<u32>,
  pub height: Option<u32>,
  /// Bits per second. Each engine's own default applies when this is `None`.
  pub bit_rate: Option<u32>,
  /// Console only; `adb screenrecord` has no `--fps` flag.
  pub fps: Option<u32>,
  /// `--display-id` for adb, `--display` for the console.
  pub display_id: Option<u64>,
  /// adb's `--bugreport`: "Add additional information, such as a timestamp
  /// overlay, that is helpful in videos captured to illustrate bugs."
  pub overlay_debug_info: bool,
  /// Absolute path of the folder to write into.
  pub directory: Option<String>,
}

/// Reject options an engine cannot honour, before anything is spawned. Pure.
pub fn validate_options(options: &RecordingOptions, engine: RecordingEngine) -> CaptureResult<()> {
  if let Some(seconds) = options.duration_seconds {
    if seconds == 0 {
      return Err(CaptureError::rejected(
        "A recording length of zero seconds records nothing. Leave the length empty to record \
         until you stop it."
          .to_string(),
      ));
    }
    if seconds > MAX_TOTAL_SECONDS {
      return Err(CaptureError::rejected(format!(
        "{seconds} seconds is longer than the {MAX_TOTAL_SECONDS}-second maximum for one \
         recording. Record until you stop it instead."
      )));
    }
  }
  if options.width.is_some() != options.height.is_some() {
    return Err(CaptureError::rejected(
      "A recording size needs both a width and a height.".to_string(),
    ));
  }
  if let (Some(width), Some(height)) = (options.width, options.height)
    && (width == 0 || height == 0)
  {
    return Err(CaptureError::rejected(
      "A recording width and height must both be greater than zero.".to_string(),
    ));
  }
  if options.bit_rate == Some(0) {
    return Err(CaptureError::rejected(
      "A recording bit rate must be greater than zero.".to_string(),
    ));
  }
  match engine {
    RecordingEngine::Adb => {
      if options.fps.is_some() {
        // Verified: `--fps` is not among screenrecord v1.4's flags, and an
        // unrecognised flag exits 2 with `screenrecord: unrecognized option`.
        return Err(CaptureError::rejected(
          "adb's screenrecord has no frame-rate setting; it encodes a frame only when the screen \
           changes. Use the emulator console engine to record at a fixed frame rate."
            .to_string(),
        ));
      }
    }
    RecordingEngine::Console => {
      super::console_display(options.display_id)?;
      if options.overlay_debug_info {
        return Err(CaptureError::rejected(
          "The debug overlay is an adb screenrecord feature; the emulator console cannot add one."
            .to_string(),
        ));
      }
      if let Some(fps) = options.fps
        && !(1..=60).contains(&fps)
      {
        return Err(CaptureError::rejected(format!(
          "{fps} frames per second is outside the console's range. Its own help says the default \
           is 24 and the maximum is 60."
        )));
      }
    }
  }
  Ok(())
}

/// Build the device command line for one `adb screenrecord` segment. Pure.
///
/// Options come before the filename because that is the shape the usage line
/// gives: `screenrecord [options] <filename>`.
pub fn screenrecord_args(
  options: &RecordingOptions,
  time_limit: Option<u32>,
  remote_path: &str,
) -> Vec<String> {
  let mut args = vec!["screenrecord".to_string()];
  if let (Some(width), Some(height)) = (options.width, options.height) {
    args.push("--size".to_string());
    args.push(format!("{width}x{height}"));
  }
  if let Some(rate) = options.bit_rate {
    args.push("--bit-rate".to_string());
    args.push(rate.to_string());
  }
  if options.overlay_debug_info {
    args.push("--bugreport".to_string());
  }
  if let Some(limit) = time_limit {
    args.push("--time-limit".to_string());
    args.push(limit.to_string());
  }
  if let Some(display) = options.display_id {
    args.push("--display-id".to_string());
    args.push(display.to_string());
  }
  // Always on: it is the only source of the frame count and the geometry, it
  // goes to stdout where `adb shell` keeps it apart from errors, and it costs
  // seven lines.
  args.push("--verbose".to_string());
  args.push(remote_path.to_string());
  args
}

/// Turn a path into a `pgrep -f` pattern that matches only itself. Pure.
///
/// `pgrep`'s PATTERN is an extended regular expression — toybox 0.8.12's own
/// usage says so — so an unescaped `.` in `part01.mp4` would match any
/// character. Every ERE metacharacter is escaped, so the pattern matches the
/// literal path and nothing else.
pub fn pgrep_pattern(remote_path: &str) -> String {
  let mut out = String::with_capacity(remote_path.len() + 8);
  for c in remote_path.chars() {
    if matches!(
      c,
      '.' | '^' | '$' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|' | '\\'
    ) {
      out.push('\\');
    }
    out.push(c);
  }
  out
}

/// Read pids out of `pgrep` output. Pure.
pub fn parse_pids(output: &str) -> Vec<u32> {
  output
    .lines()
    .map(str::trim)
    .filter(|line| !line.is_empty())
    .filter_map(|line| line.parse::<u32>().ok())
    .collect()
}

/// Where one segment is staged on the device. Pure.
pub fn device_path(stem: &str, index: usize) -> String {
  format!("{DEVICE_STAGING_DIR}/{stem}-part{:02}.mp4", index + 1)
}

/// The `part02`-style suffix for a chained segment, or `None` for a single
/// file. Pure — a one-segment recording should not be named as though it were
/// the first of many.
pub fn segment_suffix(index: usize, chained: bool) -> Option<String> {
  chained.then(|| format!("part{:02}", index + 1))
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

/// Where a recording is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RecordingState {
  /// Staging the device directory, probing the engine.
  Preparing,
  /// A `screenrecord` is running.
  Recording,
  /// Stopped; the encoder is finalising and the file is being pulled.
  Finishing,
  /// Done, with at least one file.
  Finished,
  /// Ended without producing everything it was asked for. `error` says why.
  Failed,
}

impl RecordingState {
  pub fn is_live(self) -> bool {
    matches!(self, Self::Preparing | Self::Recording | Self::Finishing)
  }
}

/// One finished file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingFile {
  /// 1-based, matching the `partNN` in the filename.
  pub index: u32,
  pub path: String,
  pub bytes: u64,
  /// The `--time-limit` this segment was given.
  pub requested_seconds: u32,
  /// From `--verbose`, when the engine printed one. adb only.
  pub encoder: Option<EncoderSummary>,
}

/// A recording, live or finished. This is the shape the frontend polls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recording {
  pub id: String,
  pub device_id: String,
  pub device_label: String,
  /// The AVD the console confirmed was on this port when the recording began.
  /// Kept beside the serial because the serial is a lease and the AVD name is
  /// the identity: a file named after a device is only trustworthy if the
  /// device was proved at the time.
  pub avd_name: String,
  pub serial: String,
  pub engine: RecordingEngine,
  pub state: RecordingState,
  /// The stamp every file in this recording shares.
  pub started_at: String,
  pub directory: String,
  pub plan: SegmentPlan,
  /// What the device's own help said, when it could be read. `None` for the
  /// console engine, which has no such probe.
  pub facts: Option<ScreenrecordFacts>,
  pub files: Vec<RecordingFile>,
  /// The geometry `--verbose` reported when the first segment started.
  pub width: Option<u32>,
  pub height: Option<u32>,
  /// Set when `state` is `failed`.
  pub error: Option<CaptureError>,
}

impl Recording {
  /// Total bytes on disk so far.
  pub fn bytes(&self) -> u64 {
    self.files.iter().map(|file| file.bytes).sum()
  }
}

/// The mutable half, behind the registry's lock.
struct Entry {
  /// Set by [`stop`]; read by the supervisor between segments.
  stop: Arc<AtomicBool>,
  /// Guarded by a plain mutex that is **only ever locked inside a synchronous
  /// scope**. Nothing in this module holds it across an `.await`; the helpers
  /// below take a closure so the guard cannot escape.
  snapshot: Mutex<Recording>,
  /// The device path of the segment running right now, so a stop can find the
  /// process that owns it. `None` between segments.
  current_remote: Mutex<Option<String>>,
  finished: Arc<AtomicBool>,
}

impl Entry {
  fn read(&self) -> Recording {
    self
      .snapshot
      .lock()
      .unwrap_or_else(|e| e.into_inner())
      .clone()
  }

  fn write(&self, change: impl FnOnce(&mut Recording)) {
    let mut guard = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
    change(&mut guard);
  }

  fn set_remote(&self, remote: Option<String>) {
    let mut guard = self
      .current_remote
      .lock()
      .unwrap_or_else(|e| e.into_inner());
    *guard = remote;
  }

  fn remote(&self) -> Option<String> {
    self
      .current_remote
      .lock()
      .unwrap_or_else(|e| e.into_inner())
      .clone()
  }
}

/// Every recording this process knows about.
#[derive(Default)]
pub struct RecordingRegistry {
  entries: Mutex<HashMap<String, Arc<Entry>>>,
}

impl RecordingRegistry {
  fn insert(&self, id: &str, entry: Arc<Entry>) {
    self
      .entries
      .lock()
      .unwrap_or_else(|e| e.into_inner())
      .insert(id.to_string(), entry);
  }

  fn get(&self, id: &str) -> Option<Arc<Entry>> {
    self
      .entries
      .lock()
      .unwrap_or_else(|e| e.into_inner())
      .get(id)
      .cloned()
  }

  /// One recording as it stands, or `None` when the id is unknown.
  ///
  /// The command layer uses this to find which device a recording belongs to,
  /// so a stop is aimed by the recording rather than by whatever device id the
  /// caller happened to send.
  pub fn get_snapshot(&self, id: &str) -> Option<Recording> {
    self.get(id).map(|entry| entry.read())
  }

  /// Every recording, newest first, live ones before finished ones.
  pub fn list(&self) -> Vec<Recording> {
    let entries: Vec<Arc<Entry>> = self
      .entries
      .lock()
      .unwrap_or_else(|e| e.into_inner())
      .values()
      .cloned()
      .collect();
    let mut all: Vec<Recording> = entries.iter().map(|entry| entry.read()).collect();
    all.sort_by(|a, b| {
      b.state
        .is_live()
        .cmp(&a.state.is_live())
        .then_with(|| b.started_at.cmp(&a.started_at))
        .then_with(|| a.id.cmp(&b.id))
    });
    all
  }

  /// Live recordings only.
  pub fn live(&self) -> Vec<Recording> {
    self
      .list()
      .into_iter()
      .filter(|recording| recording.state.is_live())
      .collect()
  }

  /// Drop finished recordings, keeping the newest `keep` of them.
  ///
  /// A session that records all day would otherwise grow this map forever.
  pub fn prune(&self, keep: usize) -> usize {
    let finished: Vec<String> = self
      .list()
      .into_iter()
      .filter(|recording| !recording.state.is_live())
      .skip(keep)
      .map(|recording| recording.id)
      .collect();
    let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
    for id in &finished {
      entries.remove(id);
    }
    finished.len()
  }
}

/// The process-wide registry.
///
/// A singleton rather than Tauri state for the same reason the console pool is
/// one: `lib.rs` is not this module's to edit, and a recording has to be
/// reachable from a supervisor task that has no `AppHandle`.
pub fn registry() -> &'static RecordingRegistry {
  static REGISTRY: OnceLock<RecordingRegistry> = OnceLock::new();
  REGISTRY.get_or_init(RecordingRegistry::default)
}

// ---------------------------------------------------------------------------
// Probing
// ---------------------------------------------------------------------------

/// Ask a device what its `screenrecord` can do.
///
/// Never fails the caller: a device that cannot answer gets
/// [`ScreenrecordFacts::unknown`], which assumes the cap and therefore chains.
/// Assuming the cap costs a seam; assuming no cap loses the recording at 180
/// seconds.
pub async fn probe(adb: &Adb, serial: &Serial) -> ScreenrecordFacts {
  let args = vec!["screenrecord".to_string(), "--help".to_string()];
  match shell::run(adb, serial, &args, Quoting::Quoted, QUICK_TIMEOUT).await {
    // `screenrecord --help` exits 0 and prints to stdout on v1.4; older builds
    // print usage to stderr on a bad invocation, so both are read.
    Ok(captured) => {
      let text = captured.combined_text();
      if text.contains("screenrecord") {
        parse_help(&text)
      } else {
        ScreenrecordFacts::unknown()
      }
    }
    Err(_) => ScreenrecordFacts::unknown(),
  }
}

// ---------------------------------------------------------------------------
// Starting
// ---------------------------------------------------------------------------

/// Begin recording. Returns as soon as the first segment is under way.
pub async fn start(target: CaptureTarget, options: RecordingOptions) -> CaptureResult<Recording> {
  let engine = options.engine.unwrap_or_default();
  validate_options(&options, engine)?;

  // The console records one thing at a time per emulator: a second `start`
  // answers `KO: Recording has already started`. Refusing here names the
  // recording that is in the way, where the console's own refusal would only
  // say that something is.
  if engine == RecordingEngine::Console
    && let Some(existing) = registry().live().into_iter().find(|recording| {
      recording.engine == RecordingEngine::Console && recording.device_id == target.id
    })
  {
    return Err(CaptureError::new(
      CaptureErrorKind::Busy,
      format!(
        "{} is already being recorded through the emulator console (recording {}). The console \
         records one thing at a time per emulator; stop that one first, or record with adb, which \
         can run more than one at once.",
        target.label, existing.id
      ),
    ));
  }

  // A day of recording would otherwise grow the registry for ever. Live
  // recordings are never pruned.
  registry().prune(KEEP_FINISHED_RECORDINGS);

  let directory = resolve_dir(options.directory.as_deref(), default_recording_dir())?;
  ensure_dir(&target.label, "save the recording", &directory)?;
  if engine == RecordingEngine::Console && directory.to_string_lossy().contains(' ') {
    // Measured: `screenrecord start "/tmp/a b.webm"` answers
    // `KO: Must specify output file (see help screenrecord start).`
    return Err(CaptureError::rejected(format!(
      "The emulator console cannot write to {} because the path contains a space; it splits its \
       arguments on spaces. Choose a folder without spaces, or record with adb instead.",
      directory.display()
    )));
  }

  let (facts, limit) = match engine {
    RecordingEngine::Adb => {
      let facts = probe(&target.adb, &target.serial).await;
      // The help is a floor rather than a contract — `--output-format` is
      // absent from v1.4's help and still accepted — so a missing flag is
      // logged, never used to refuse. A refusal here would break a device
      // whose binary is newer than its own documentation.
      if !facts.flags.is_empty() {
        for (wanted, flag) in [
          (options.overlay_debug_info, "--bugreport"),
          (options.display_id.is_some(), "--display-id"),
        ] {
          if wanted && !facts.has_flag(flag) {
            log::warn!(
              "{}: screenrecord {} does not list {flag} in its help; sending it anyway",
              target.label,
              facts.version.as_deref().unwrap_or("(unknown version)")
            );
          }
        }
      }
      let limit = facts.time_limit;
      (Some(facts), limit)
    }
    // The console's own help is explicit and fixed: `Default/maximum is 180`.
    RecordingEngine::Console => (None, TimeLimit::HardCap(DEFAULT_TIME_LIMIT_SECONDS)),
  };
  let plan = plan_segments(options.duration_seconds, limit);
  log::info!(
    "{}: recording with {engine:?}, {} segment(s){}, limit {:?}",
    target.label,
    plan.segments.len(),
    match plan.total_seconds() {
      Some(total) => format!(" totalling {total}s"),
      None => " repeating until stopped".to_string(),
    },
    limit
  );

  if engine == RecordingEngine::Adb {
    // Segments of a recording that a crash or a quit cut off stay in the
    // guest's staging folder, unseen. With no adb recording live on this
    // device, nothing in it is in use.
    if !adb_recording_live(&registry().live(), &target.id) {
      let sweep = vec![
        "rm".to_string(),
        "-rf".to_string(),
        DEVICE_STAGING_DIR.to_string(),
      ];
      if let Err(error) = shell::run(
        &target.adb,
        &target.serial,
        &sweep,
        Quoting::Quoted,
        QUICK_TIMEOUT,
      )
      .await
      {
        log::warn!(
          "{}: could not clear {DEVICE_STAGING_DIR}: {error}",
          target.label
        );
      }
    }
    // A missing directory makes screenrecord exit 1 with `Unable to open '…':
    // No such file or directory`, so it is created rather than hoped for.
    let mkdir = vec![
      "mkdir".to_string(),
      "-p".to_string(),
      DEVICE_STAGING_DIR.to_string(),
    ];
    shell::run(
      &target.adb,
      &target.serial,
      &mkdir,
      Quoting::Quoted,
      QUICK_TIMEOUT,
    )
    .await
    .map_err(|e| CaptureError::from_adb(&target.label, "prepare the device for recording", e))?
    .require("shell mkdir")
    .map_err(|e| CaptureError::from_adb(&target.label, "prepare the device for recording", e))?;
  }

  let id = uuid::Uuid::new_v4().to_string();
  let stamp = now_label();
  let recording = Recording {
    id: id.clone(),
    device_id: target.id.clone(),
    device_label: target.label.clone(),
    avd_name: target.avd_name.clone(),
    serial: target.serial.as_str().to_string(),
    engine,
    state: RecordingState::Preparing,
    started_at: stamp.clone(),
    directory: directory.to_string_lossy().into_owned(),
    plan: plan.clone(),
    facts,
    files: Vec::new(),
    width: None,
    height: None,
    error: None,
  };

  let entry = Arc::new(Entry {
    stop: Arc::new(AtomicBool::new(false)),
    snapshot: Mutex::new(recording.clone()),
    current_remote: Mutex::new(None),
    finished: Arc::new(AtomicBool::new(false)),
  });
  registry().insert(&id, Arc::clone(&entry));

  let run = Run {
    target,
    options,
    engine,
    plan,
    directory,
    stamp,
    entry: Arc::clone(&entry),
  };
  tauri::async_runtime::spawn(async move {
    let entry = Arc::clone(&run.entry);
    supervise(run).await;
    entry.finished.store(true, Ordering::SeqCst);
  });

  Ok(recording)
}

/// True when an adb recording of this device is live, so the guest's staging
/// folder is in use. Pure.
pub fn adb_recording_live(live: &[Recording], device_id: &str) -> bool {
  live
    .iter()
    .any(|recording| recording.device_id == device_id && recording.engine == RecordingEngine::Adb)
}

/// Everything one supervisor task owns.
struct Run {
  target: CaptureTarget,
  options: RecordingOptions,
  engine: RecordingEngine,
  plan: SegmentPlan,
  directory: PathBuf,
  stamp: String,
  entry: Arc<Entry>,
}

/// Run the segments until the plan is done or a stop arrives.
async fn supervise(run: Run) {
  let Run {
    target,
    options,
    engine,
    plan,
    directory,
    stamp,
    entry,
  } = run;
  let stem = file_name(&NamePlan {
    device: &target.label,
    stamp: &stamp,
    suffix: None,
    extension: "x",
  });
  let stem = stem.trim_end_matches(".x").to_string();

  // The state machine, in one place so it cannot drift:
  //   Preparing -> (per segment: Recording -> Finishing) -> Finished | Failed
  // `Recording` is set at the top of every segment and `Finishing` by the
  // segment runner the moment its recorder exits, so a chained recording reads
  // as `recording` again while the next segment runs rather than sticking at
  // `finishing` for the rest of its life — which is what an earlier version of
  // this loop did, because it tried to decide the transition from the plan
  // instead of from where it actually was.
  let mut index = 0usize;
  loop {
    if entry.stop.load(Ordering::SeqCst) {
      break;
    }
    let Some(seconds) = segment_length(&plan, index) else {
      break;
    };
    entry.write(|recording| recording.state = RecordingState::Recording);
    let segment = Segment {
      target: &target,
      options: &options,
      entry: &entry,
      directory: &directory,
      stem: &stem,
      index,
      seconds,
    };
    let outcome = match engine {
      RecordingEngine::Adb => run_adb_segment(&segment).await,
      RecordingEngine::Console => run_console_segment(&segment).await,
    };
    entry.set_remote(None);
    match outcome {
      Ok(file) => entry.write(|recording| recording.files.push(file)),
      Err(error) => {
        // Before the state ends, so a poll that sees the end finds the files
        // in the capture list. A failed recording keeps what it pulled.
        super::history::remember_recording(&entry.read());
        entry.write(|recording| {
          recording.state = RecordingState::Failed;
          recording.error = Some(error);
        });
        return;
      }
    }
    index += 1;
  }

  super::history::remember_recording(&entry.read());
  entry.write(|recording| {
    recording.state = if recording.files.is_empty() {
      RecordingState::Failed
    } else {
      RecordingState::Finished
    };
    if recording.files.is_empty() && recording.error.is_none() {
      recording.error = Some(CaptureError::new(
        CaptureErrorKind::Refused,
        "The recording stopped before any file was written.".to_string(),
      ));
    }
  });
  let final_state = entry.read();
  log::info!(
    "{}: recording {} ended as {:?} with {} file(s), {} bytes",
    final_state.device_label,
    final_state.id,
    final_state.state,
    final_state.files.len(),
    final_state.bytes()
  );
}

/// How long segment `index` runs, or `None` when the plan is complete. Pure.
pub fn segment_length(plan: &SegmentPlan, index: usize) -> Option<u32> {
  if let Some(seconds) = plan.segments.get(index) {
    return Some(*seconds);
  }
  plan.repeat.then(|| plan.segments.last().copied())?
}

/// Everything one segment needs, so a runner takes a subject rather than a list
/// of seven positional arguments that are easy to transpose.
struct Segment<'a> {
  target: &'a CaptureTarget,
  options: &'a RecordingOptions,
  entry: &'a Arc<Entry>,
  directory: &'a std::path::Path,
  /// The filename stem every segment of this recording shares. Only the adb
  /// engine uses it, to name the staging file on the device.
  stem: &'a str,
  index: usize,
  seconds: u32,
}

async fn run_adb_segment(segment: &Segment<'_>) -> CaptureResult<RecordingFile> {
  let &Segment {
    target,
    options,
    entry,
    directory,
    stem,
    index,
    seconds,
  } = segment;
  let remote = device_path(stem, index);
  let args = screenrecord_args(options, Some(seconds), &remote);
  entry.set_remote(Some(remote.clone()));

  let captured = shell::run(
    &target.adb,
    &target.serial,
    &args,
    Quoting::Quoted,
    Duration::from_secs(u64::from(seconds)) + SEGMENT_GRACE,
  )
  .await
  .map_err(|e| CaptureError::from_adb(&target.label, "record the screen", e))?;

  // `adb shell` propagates the remote exit code, which is the whole reason
  // this is not `exec-out`. Measured: a missing directory exits 1 with
  // `Unable to open '…': No such file or directory`.
  let verbose = captured.stdout_text();
  captured
    .require("shell screenrecord")
    .map_err(|e| CaptureError::from_adb(&target.label, "record the screen", e))?;

  if let Some((width, height)) = parse_display_line(&verbose) {
    entry.write(|recording| {
      recording.width.get_or_insert(width);
      recording.height.get_or_insert(height);
    });
  }
  // The recorder has exited; what is left is the pull. Unconditional, because
  // the loop sets `Recording` again at the top of the next segment.
  entry.write(|recording| recording.state = RecordingState::Finishing);

  let suffix = segment_suffix(index, entry.read().plan.chained);
  let name = file_name(&NamePlan {
    device: &target.label,
    stamp: &entry.read().started_at,
    suffix: suffix.as_deref(),
    extension: RecordingEngine::Adb.extension(),
  });
  let stem_only = name.trim_end_matches(".mp4");
  let local = unique_path_on_disk(directory, stem_only, RecordingEngine::Adb.extension());

  transfer::pull(
    &target.adb,
    &target.serial,
    &remote,
    &local,
    PullOptions::default(),
  )
  .await
  .map_err(|e| CaptureError::from_adb(&target.label, "copy the recording off the device", e))?;

  // Best effort: a staging file left behind costs disk on the guest, not
  // correctness, and a device that has already gone away cannot be tidied.
  let _ = shell::run(
    &target.adb,
    &target.serial,
    &["rm".to_string(), "-f".to_string(), remote.clone()],
    Quoting::Quoted,
    QUICK_TIMEOUT,
  )
  .await;

  let bytes = std::fs::metadata(&local).map(|m| m.len()).unwrap_or(0);
  if bytes == 0 {
    return Err(CaptureError::detailed(
      CaptureErrorKind::Refused,
      &target.label,
      "record the screen",
      format!("{} came back empty.", local.display()),
    ));
  }

  Ok(RecordingFile {
    index: index as u32 + 1,
    path: local.to_string_lossy().into_owned(),
    bytes,
    requested_seconds: seconds,
    encoder: parse_encoder_summary(&verbose),
  })
}

/// The console writes straight to the host, so there is no device path and no
/// pull — which is why `stem` goes unused here.
async fn run_console_segment(segment: &Segment<'_>) -> CaptureResult<RecordingFile> {
  let &Segment {
    target,
    options,
    entry,
    directory,
    index,
    seconds,
    ..
  } = segment;
  let suffix = segment_suffix(index, entry.read().plan.chained);
  let name = file_name(&NamePlan {
    device: &target.label,
    stamp: &entry.read().started_at,
    suffix: suffix.as_deref(),
    extension: RecordingEngine::Console.extension(),
  });
  let stem_only = name.trim_end_matches(".webm");
  let local = unique_path_on_disk(directory, stem_only, RecordingEngine::Console.extension());

  let verb = Verb::ScreenrecordStart {
    file: local.to_string_lossy().into_owned(),
    options: RecordOptions {
      width: options.width,
      height: options.height,
      bit_rate: options.bit_rate,
      time_limit: Some(seconds),
      fps: options.fps,
      display: super::console_display(options.display_id)?,
    },
  };
  pool()
    .execute(&target.console, &verb)
    .await
    .map_err(|e| CaptureError::from_console(&target.label, "start recording", e))?;
  // There is no device-side process to signal, so the stop path uses
  // `screenrecord stop`. The marker is the local path, kept for symmetry with
  // the adb engine and so the UI can name the file that is being written.
  entry.set_remote(Some(local.to_string_lossy().into_owned()));

  // The console's `start` returns immediately; the emulator records in the
  // background and stops itself at the time limit. Waiting in small steps is
  // what lets a stop arrive in between.
  let deadline = tokio::time::Instant::now() + Duration::from_secs(u64::from(seconds));
  while tokio::time::Instant::now() < deadline {
    if entry.stop.load(Ordering::SeqCst) {
      break;
    }
    tokio::time::sleep(STOP_POLL.max(Duration::from_millis(100))).await;
  }

  entry.write(|recording| recording.state = RecordingState::Finishing);
  // Always sent: `stop` on an already-stopped recorder answers
  // `OK: recording is already stopped.`, so it is safe after the time limit
  // expired on its own.
  let _ = pool()
    .execute(&target.console, &Verb::ScreenrecordStop)
    .await;

  // The muxer needs a moment after `stop` before the file is complete.
  let bytes = wait_for_file(&local).await;
  if bytes == 0 {
    return Err(CaptureError::detailed(
      CaptureErrorKind::Refused,
      &target.label,
      "record the screen through the emulator console",
      format!(
        "the console answered OK but wrote nothing to {}.",
        local.display()
      ),
    ));
  }

  Ok(RecordingFile {
    index: index as u32 + 1,
    path: local.to_string_lossy().into_owned(),
    bytes,
    requested_seconds: seconds,
    encoder: None,
  })
}

/// Wait for a file to appear and stop growing, up to [`STOP_TIMEOUT`].
async fn wait_for_file(path: &std::path::Path) -> u64 {
  let mut last = 0u64;
  let mut stable = 0u32;
  let deadline = tokio::time::Instant::now() + STOP_TIMEOUT;
  while tokio::time::Instant::now() < deadline {
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if size > 0 && size == last {
      stable += 1;
      // Three identical readings 150 ms apart: the muxer has finished.
      if stable >= 3 {
        return size;
      }
    } else {
      stable = 0;
    }
    last = size;
    tokio::time::sleep(Duration::from_millis(150)).await;
  }
  last
}

// ---------------------------------------------------------------------------
// Stopping
// ---------------------------------------------------------------------------

/// Stop a recording and wait for its last file to land.
///
/// For the adb engine this sends `SIGINT` to the **device-side** process that
/// owns this recording's file, found by `pgrep -f` on the path. That is what
/// makes the MP4 readable: killing the host-side `adb` instead is a race that
/// truncates the tail and, once during this work, produced a file `ffprobe`
/// could not read a duration from.
pub async fn stop(id: &str, target: Option<&CaptureTarget>) -> CaptureResult<Recording> {
  let entry = registry().get(id).ok_or_else(|| {
    CaptureError::new(
      CaptureErrorKind::NotFound,
      format!("There is no recording with the id {id:?}. It may have already finished."),
    )
  })?;
  let snapshot = entry.read();
  if !snapshot.state.is_live() {
    return Ok(snapshot);
  }

  entry.stop.store(true, Ordering::SeqCst);

  let Some(target) = target else {
    // No target means the device could not be resolved — it has stopped, or
    // its port now belongs to somebody else. Either way there is nothing left
    // to signal, and every *other* live recording of that device is in the same
    // position, so they are stopped too rather than left to start a fresh
    // segment against a serial that is gone.
    stop_for_device(&snapshot.device_id);
    return Ok(wait_for_finish(&entry).await);
  };

  match snapshot.engine {
    RecordingEngine::Adb => {
      if let Some(remote) = entry.remote() {
        signal_device_recorder(target, &remote).await;
      }
    }
    RecordingEngine::Console => {
      let _ = pool()
        .execute(&target.console, &Verb::ScreenrecordStop)
        .await;
    }
  }

  Ok(wait_for_finish(&entry).await)
}

/// Wait for the supervisor to close a recording out, up to [`STOP_TIMEOUT`].
///
/// A poll rather than a notification, deliberately: a `tokio::sync::Notify`
/// fired before the waiter arrives is lost, and the hang that follows only ever
/// shows up on a machine fast enough to lose the race. Fifty milliseconds is
/// nothing next to the seconds a muxer takes to finalise.
///
/// Coming back at the deadline is not a failure. The recording is still
/// `finishing` and the next `recording_status` will show its file, which is more
/// use to a caller than a command that never returns.
async fn wait_for_finish(entry: &Arc<Entry>) -> Recording {
  let deadline = tokio::time::Instant::now() + STOP_TIMEOUT;
  while tokio::time::Instant::now() < deadline {
    if entry.finished.load(Ordering::SeqCst) {
      break;
    }
    tokio::time::sleep(STOP_POLL).await;
  }
  entry.read()
}

/// Send `SIGINT` to the device-side `screenrecord` that owns `remote_path`.
///
/// Best effort by design: the recorder may already have hit its own time limit,
/// in which case there is nothing to signal and the segment ends normally.
async fn signal_device_recorder(target: &CaptureTarget, remote_path: &str) {
  let pattern = pgrep_pattern(remote_path);
  let Ok(found) = shell::run(
    &target.adb,
    &target.serial,
    &["pgrep".to_string(), "-f".to_string(), pattern],
    Quoting::Quoted,
    QUICK_TIMEOUT,
  )
  .await
  else {
    return;
  };
  // `pgrep` exits 1 when nothing matched, which is a normal answer here.
  for pid in parse_pids(&found.stdout_text()) {
    let _ = shell::run(
      &target.adb,
      &target.serial,
      &["kill".to_string(), "-INT".to_string(), pid.to_string()],
      Quoting::Quoted,
      QUICK_TIMEOUT,
    )
    .await;
  }
}

/// Everything the registry knows, newest first.
pub fn status() -> Vec<Recording> {
  registry().list()
}

/// Finish every live recording of a device and wait for its files, while the
/// emulator still runs.
///
/// For the stop, restart and quit paths. A recording's file is in the guest
/// until it is pulled, so an emulator that exits first takes the file with it.
/// Each recording is stopped the same way the Stop button does it. Returns how
/// many were live.
pub async fn finish_for_device(device: &crate::device::Device) -> usize {
  let ids: Vec<String> = registry()
    .live()
    .into_iter()
    .filter(|recording| recording.device_id == device.id)
    .map(|recording| recording.id)
    .collect();
  if ids.is_empty() {
    return 0;
  }
  let target = super::resolve_device(device).await.ok();
  for id in &ids {
    if let Err(error) = stop(id, target.as_ref()).await {
      log::warn!("could not finish recording {id} of {}: {error}", device.id);
    }
  }
  ids.len()
}

/// Stop every live recording aimed at one device. Returns how many were live.
///
/// For the device-stop path in `runtime::supervisor`, which has no `AppHandle`
/// and no [`CaptureTarget`] to hand — the emulator it would talk to is the one
/// going away. There is nothing to signal on a device that is already gone; the
/// point is the flag. Without it a repeating plan would start a **new** segment
/// against a dead serial the moment the current one returns, and keep doing so.
///
/// The segment already in flight needs no help: when the emulator goes, the adb
/// transport closes and `adb shell` returns on its own rather than sitting out
/// its deadline.
pub fn stop_for_device(device_id: &str) -> usize {
  let live: Vec<Arc<Entry>> = {
    let entries = registry().entries.lock().unwrap_or_else(|e| e.into_inner());
    entries.values().cloned().collect()
  };
  let mut stopped = 0;
  for entry in live {
    let snapshot = entry.read();
    if snapshot.state.is_live() && snapshot.device_id == device_id {
      entry.stop.store(true, Ordering::SeqCst);
      stopped += 1;
    }
  }
  if stopped > 0 {
    log::info!("stopped {stopped} recording(s) because {device_id} went away");
  }
  stopped
}

/// Stop every live recording, whatever device it belongs to. Returns how many
/// were live.
///
/// For the app's exit path. Not a loop over the device catalog: at exit this
/// registry is the authority on what is recording, and a recording whose device
/// record was already cleared — by a crash, a reconcile or a delete — is
/// exactly the one a catalog loop would miss and exactly the one that leaves a
/// `screenrecord` running on the guest.
pub fn stop_all() -> usize {
  let live: Vec<Arc<Entry>> = {
    let entries = registry().entries.lock().unwrap_or_else(|e| e.into_inner());
    entries.values().cloned().collect()
  };
  let mut stopped = 0;
  for entry in live {
    if entry.read().state.is_live() {
      entry.stop.store(true, Ordering::SeqCst);
      stopped += 1;
    }
  }
  stopped
}

#[cfg(test)]
mod tests {
  use super::*;

  /// The exact text `adb -s emulator-5554 shell screenrecord --help` printed on
  /// this machine, Android 16 / API 36, screenrecord v1.4. Copied verbatim,
  /// wrapped lines and double spaces included.
  const HELP_V1_4: &str = "\
Usage: screenrecord [options] <filename>

Android screenrecord v1.4.  Records the device's display to a .mp4 file.

Options:
--size WIDTHxHEIGHT
    Set the video size, e.g. \"1280x720\".  Default is the device's main
    display resolution (if supported), 1280x720 if not.  For best results,
    use a size supported by the AVC encoder.
--bit-rate RATE
    Set the video bit rate, in bits per second.  Value may be specified as
    bits or megabits, e.g. '4000000' is equivalent to '4M'.  Default 20Mbps.
--bugreport
    Add additional information, such as a timestamp overlay, that is helpful
    in videos captured to illustrate bugs.
--time-limit TIME
    Set the maximum recording time, in seconds.  Default is 180. Set to 0
    to remove the time limit.
--display-id ID
    specify the physical display ID to record. Default is the primary display.
    see \"dumpsys SurfaceFlinger --display-id\" for valid display IDs.
--verbose
    Display interesting information on stdout.
--version
    Show Android screenrecord version.
--help
    Show this message.

Recording continues until Ctrl-C is hit or the time limit is reached.
";

  /// The pre-Android-11 wording, from the AOSP source of
  /// `frameworks/av/cmds/screenrecord`. **Not** captured from a device on this
  /// machine — there is no old system image here — and the code says so too.
  const HELP_OLD: &str = "\
Usage: screenrecord [options] <filename>

Android screenrecord v1.2.  Records the device's display to a .mp4 file.

Options:
--size WIDTHxHEIGHT
    Set the video size, e.g. \"1280x720\".
--bit-rate RATE
    Set the video bit rate, in megabits per second.  Default 4Mbps.
--time-limit TIME
    Set the maximum recording time, in seconds.  Default / maximum is 180.
--verbose
    Display interesting information on stdout.
--help
    Show this message.

Recording continues until Ctrl-C is hit or the time limit is reached.
";

  // -- reading the help ----------------------------------------------------

  /// The finding this whole module rests on: on v1.4 the limit is a default,
  /// not a ceiling. Confirmed on the device itself — `--time-limit 0` and
  /// `--time-limit 200` were both accepted.
  #[test]
  fn v1_4_reports_a_limit_that_can_be_removed() {
    let facts = parse_help(HELP_V1_4);
    assert_eq!(facts.version.as_deref(), Some("1.4"));
    assert_eq!(facts.time_limit, TimeLimit::Removable);
    assert_eq!(facts.time_limit.ceiling(), None);
    assert!(!facts.time_limit.caps_at(3600));
  }

  #[test]
  fn the_old_wording_is_read_as_a_hard_cap() {
    let facts = parse_help(HELP_OLD);
    assert_eq!(facts.version.as_deref(), Some("1.2"));
    assert_eq!(facts.time_limit, TimeLimit::HardCap(180));
    assert_eq!(facts.time_limit.ceiling(), Some(180));
    assert!(facts.time_limit.caps_at(181));
    assert!(!facts.time_limit.caps_at(180));
  }

  /// Every flag v1.4 lists, in order. `--output-format` is deliberately absent:
  /// it is not in the help and yet `--output-format=h264` was accepted, which
  /// is why a missing flag is never a reason to refuse.
  #[test]
  fn every_flag_in_the_help_is_collected() {
    let facts = parse_help(HELP_V1_4);
    assert_eq!(
      facts.flags,
      vec![
        "--size",
        "--bit-rate",
        "--bugreport",
        "--time-limit",
        "--display-id",
        "--verbose",
        "--version",
        "--help",
      ]
    );
    assert!(facts.has_flag("--bugreport"));
    assert!(
      !facts.has_flag("--output-format"),
      "absent from the help, and still accepted by the binary"
    );
    assert!(!parse_help(HELP_OLD).has_flag("--display-id"));
  }

  /// A device that says nothing must chain rather than gamble: assuming the cap
  /// costs a seam, assuming no cap loses everything past 180 seconds.
  #[test]
  fn unreadable_help_falls_back_to_the_cautious_assumption() {
    for text in ["", "command not found", "screenrecord: no such tool"] {
      let facts = parse_help(text);
      assert_eq!(facts.time_limit, TimeLimit::Assumed(180), "{text:?}");
      assert_eq!(facts.time_limit.ceiling(), Some(180));
      assert_eq!(facts.version, None);
    }
    assert_eq!(
      ScreenrecordFacts::unknown().time_limit,
      TimeLimit::Assumed(180)
    );
  }

  /// A future build could raise the cap. The number is read, never assumed.
  #[test]
  fn a_different_cap_is_read_from_the_text_rather_than_hard_coded() {
    let help = "Android screenrecord v1.3.\n--time-limit TIME\n    Default / maximum is 600.\n";
    assert_eq!(parse_help(help).time_limit, TimeLimit::HardCap(600));
  }

  /// "maximum" elsewhere in the help must not be read as a time-limit cap.
  #[test]
  fn the_cap_is_only_read_from_the_time_limit_section() {
    let help = "Android screenrecord v1.4.\n--size WIDTHxHEIGHT\n    The maximum is 4096.\n\
                --time-limit TIME\n    Default is 180. Set to 0\n    to remove the time limit.\n";
    assert_eq!(parse_help(help).time_limit, TimeLimit::Removable);
  }

  // -- verbose output ------------------------------------------------------

  /// Captured live: the emulator recorded 9 frames in 3 seconds because the
  /// screen was still. Surfacing it is what stops a user thinking a 3-second
  /// recording only captured 9 frames' worth of time.
  #[test]
  fn the_encoder_summary_is_read_from_verbose_output() {
    let verbose = "Display is 2424x1080 @60.00fps (orientation=ROTATION_270), layerStack=0\n\
                   Configuring recorder for 2424x1080 video/avc at 20.00Mbps\n\
                   Content area is 2424x1080 at offset x=0 y=0\n\
                   Encoder stopping; recorded 9 frames in 3 seconds\n\
                   Stopping encoder and muxer\n";
    assert_eq!(
      parse_encoder_summary(verbose),
      Some(EncoderSummary {
        frames: 9,
        seconds: 3
      })
    );
  }

  #[test]
  fn a_recording_with_no_summary_line_reports_none() {
    assert_eq!(parse_encoder_summary(""), None);
    assert_eq!(
      parse_encoder_summary("Display is 1080x2424 @60.00fps"),
      None
    );
  }

  /// The same emulator reported both orientations minutes apart, so the shape
  /// is read from the run rather than from the AVD.
  #[test]
  fn the_display_geometry_is_read_from_the_first_verbose_line() {
    assert_eq!(
      parse_display_line("Display is 2424x1080 @60.00fps (orientation=ROTATION_270), layerStack=0"),
      Some((2424, 1080))
    );
    assert_eq!(
      parse_display_line("Display is 1080x2424 @60.00fps (orientation=ROTATION_0), layerStack=0"),
      Some((1080, 2424))
    );
    assert_eq!(parse_display_line("nothing here"), None);
    assert_eq!(parse_display_line("Display is broken"), None);
  }

  // -- planning ------------------------------------------------------------

  #[test]
  fn a_short_recording_is_one_invocation_on_any_device() {
    for limit in [
      TimeLimit::Removable,
      TimeLimit::HardCap(180),
      TimeLimit::Assumed(180),
    ] {
      let plan = plan_segments(Some(60), limit);
      assert_eq!(plan.segments, vec![60], "{limit:?}");
      assert!(!plan.chained, "{limit:?}");
      assert_eq!(plan.reason, ChainReason::NotChained);
      assert_eq!(plan.total_seconds(), Some(60));
    }
  }

  /// The headline behaviour: on a modern device a ten-minute recording is ONE
  /// file, because the device said its limit can be removed.
  #[test]
  fn a_long_recording_on_a_modern_device_is_still_one_file() {
    let plan = plan_segments(Some(600), TimeLimit::Removable);
    assert_eq!(plan.segments, vec![600]);
    assert!(!plan.chained);
    assert_eq!(plan.reason, ChainReason::NotChained);
  }

  /// And on a capped device it is chained, with the reason recorded so the UI
  /// can say so rather than silently producing four files.
  #[test]
  fn a_long_recording_on_a_capped_device_is_chained_and_says_why() {
    let plan = plan_segments(Some(600), TimeLimit::HardCap(180));
    assert_eq!(plan.segments, vec![180, 180, 180, 60]);
    assert!(plan.chained);
    assert_eq!(plan.reason, ChainReason::DeviceCap);
    assert_eq!(plan.segment_ceiling, Some(180));
    assert_eq!(plan.total_seconds(), Some(600));
  }

  #[test]
  fn an_exact_multiple_of_the_cap_produces_no_empty_tail() {
    let plan = plan_segments(Some(360), TimeLimit::HardCap(180));
    assert_eq!(plan.segments, vec![180, 180]);
    assert_eq!(plan.total_seconds(), Some(360));
  }

  #[test]
  fn one_second_over_the_cap_is_two_segments() {
    let plan = plan_segments(Some(181), TimeLimit::HardCap(180));
    assert_eq!(plan.segments, vec![180, 1]);
  }

  /// Even where the device would take `--time-limit 0`, an open recording gets
  /// bounded segments so each invocation has a deadline of its own.
  #[test]
  fn an_open_ended_recording_repeats_a_bounded_segment() {
    let plan = plan_segments(None, TimeLimit::Removable);
    assert_eq!(plan.segments, vec![OPEN_SEGMENT_SECONDS]);
    assert!(plan.repeat);
    assert_eq!(plan.reason, ChainReason::OpenEnded);
    assert_eq!(plan.total_seconds(), None);

    let capped = plan_segments(None, TimeLimit::HardCap(180));
    assert_eq!(capped.segments, vec![180]);
    assert!(capped.repeat);
  }

  /// A repeating plan must keep answering past the end of its list, and a fixed
  /// one must stop exactly at it.
  #[test]
  fn segment_lengths_run_out_for_a_fixed_plan_and_never_for_a_repeating_one() {
    let fixed = plan_segments(Some(400), TimeLimit::HardCap(180));
    assert_eq!(segment_length(&fixed, 0), Some(180));
    assert_eq!(segment_length(&fixed, 1), Some(180));
    assert_eq!(segment_length(&fixed, 2), Some(40));
    assert_eq!(segment_length(&fixed, 3), None);

    let open = plan_segments(None, TimeLimit::HardCap(180));
    assert_eq!(segment_length(&open, 0), Some(180));
    assert_eq!(segment_length(&open, 99), Some(180));
  }

  /// The shape `src/types/capture.ts` mirrors. An adjacently-tagged enum is
  /// easy to get wrong in TypeScript — the unit variant carries no `seconds`
  /// key at all — so the exact JSON is pinned here.
  #[test]
  fn the_time_limit_serialises_as_the_tagged_union_the_types_file_declares() {
    assert_eq!(
      serde_json::to_value(TimeLimit::Removable).expect("serialize"),
      serde_json::json!({ "kind": "removable" })
    );
    assert_eq!(
      serde_json::to_value(TimeLimit::HardCap(180)).expect("serialize"),
      serde_json::json!({ "kind": "hardCap", "seconds": 180 })
    );
    assert_eq!(
      serde_json::to_value(TimeLimit::Assumed(180)).expect("serialize"),
      serde_json::json!({ "kind": "assumed", "seconds": 180 })
    );
  }

  #[test]
  fn the_probed_facts_serialise_with_the_keys_the_ui_reads() {
    let json = serde_json::to_value(parse_help(HELP_V1_4)).expect("serialize");
    assert_eq!(json["version"], "1.4");
    assert_eq!(json["timeLimit"]["kind"], "removable");
    assert_eq!(json["flags"][0], "--size");
    assert_eq!(
      serde_json::to_value(ScreenrecordFacts::unknown()).expect("serialize")["version"],
      serde_json::Value::Null
    );
  }

  #[test]
  fn a_plan_serialises_with_the_reason_the_ui_shows() {
    let json =
      serde_json::to_value(plan_segments(Some(600), TimeLimit::HardCap(180))).expect("serialize");
    assert_eq!(json["reason"], "deviceCap");
    assert_eq!(json["chained"], true);
    assert_eq!(json["segments"][0], 180);
    assert_eq!(json["segmentCeiling"], 180);
  }

  // -- argv ----------------------------------------------------------------

  /// `screenrecord [options] <filename>`: the options come first, and
  /// `--verbose` is always on because it is the only source of the frame count.
  #[test]
  fn the_default_segment_is_a_time_limit_and_the_path() {
    assert_eq!(
      screenrecord_args(
        &RecordingOptions::default(),
        Some(180),
        "/sdcard/emufleet/a-part01.mp4"
      ),
      vec![
        "screenrecord",
        "--time-limit",
        "180",
        "--verbose",
        "/sdcard/emufleet/a-part01.mp4",
      ]
    );
  }

  /// Every flag here was read out of v1.4's own help, and the order matches its
  /// usage line.
  #[test]
  fn every_option_renders_in_the_order_the_usage_line_gives() {
    let options = RecordingOptions {
      width: Some(1280),
      height: Some(720),
      bit_rate: Some(4_000_000),
      display_id: Some(4619827259835644672),
      overlay_debug_info: true,
      ..RecordingOptions::default()
    };
    assert_eq!(
      screenrecord_args(&options, Some(60), "/sdcard/emufleet/a.mp4"),
      vec![
        "screenrecord",
        "--size",
        "1280x720",
        "--bit-rate",
        "4000000",
        "--bugreport",
        "--time-limit",
        "60",
        "--display-id",
        "4619827259835644672",
        "--verbose",
        "/sdcard/emufleet/a.mp4",
      ]
    );
  }

  #[test]
  fn no_time_limit_leaves_the_flag_off_entirely() {
    let args = screenrecord_args(&RecordingOptions::default(), None, "/sdcard/a.mp4");
    assert!(!args.iter().any(|a| a == "--time-limit"), "{args:?}");
    assert_eq!(args.last().map(String::as_str), Some("/sdcard/a.mp4"));
  }

  /// The path is always last, because BSD `getopt_long` stops permuting at the
  /// first non-option argument.
  #[test]
  fn the_output_path_is_always_the_final_argument() {
    let options = RecordingOptions {
      width: Some(1280),
      height: Some(720),
      overlay_debug_info: true,
      ..RecordingOptions::default()
    };
    let args = screenrecord_args(&options, Some(30), "/sdcard/z.mp4");
    assert_eq!(args.last().map(String::as_str), Some("/sdcard/z.mp4"));
  }

  // -- finding the device-side process ------------------------------------

  /// `pgrep`'s pattern is an extended regex — toybox 0.8.12 says so in its own
  /// usage — so an unescaped `.` would match any character and could stop the
  /// wrong recording.
  #[test]
  fn a_pgrep_pattern_escapes_every_regex_metacharacter() {
    assert_eq!(
      pgrep_pattern("/sdcard/emufleet/rec-20260829-054000-part01.mp4"),
      r"/sdcard/emufleet/rec-20260829-054000-part01\.mp4"
    );
    assert_eq!(pgrep_pattern("a+b*c?d"), r"a\+b\*c\?d");
    assert_eq!(pgrep_pattern("x[1]y(2)z{3}"), r"x\[1\]y\(2\)z\{3\}");
    assert_eq!(pgrep_pattern("^start$"), r"\^start\$");
    assert_eq!(pgrep_pattern(r"back\slash"), r"back\\slash");
  }

  /// A slash is not an ERE metacharacter, so a path stays readable.
  #[test]
  fn a_pgrep_pattern_leaves_path_separators_alone() {
    assert_eq!(pgrep_pattern("/sdcard/emufleet"), "/sdcard/emufleet");
  }

  /// Two recordings can run on one device — measured, two concurrent
  /// invocations both wrote their files — so the pattern must match one path,
  /// and the pids that come back are that path's alone.
  #[test]
  fn pids_are_read_one_per_line() {
    assert_eq!(parse_pids("27469\n"), vec![27469]);
    assert_eq!(parse_pids("  27469  \n  27470\n"), vec![27469, 27470]);
    assert_eq!(parse_pids(""), Vec::<u32>::new());
    assert_eq!(parse_pids("\n\n"), Vec::<u32>::new());
  }

  /// `pgrep` exits 1 with no output when nothing matched, which is a normal
  /// answer: the recorder may already have hit its own time limit.
  #[test]
  fn no_match_yields_no_pids_rather_than_a_bad_one() {
    assert_eq!(parse_pids("no such process"), Vec::<u32>::new());
    assert_eq!(parse_pids("-1"), Vec::<u32>::new());
  }

  // -- paths ---------------------------------------------------------------

  /// A missing directory makes screenrecord exit 1 with `Unable to open '…':
  /// No such file or directory`, so the staging directory is created and every
  /// segment lands inside it.
  #[test]
  fn a_device_path_is_numbered_inside_the_staging_directory() {
    assert_eq!(
      device_path("My-Pixel-20260829-054000", 0),
      "/sdcard/emufleet/My-Pixel-20260829-054000-part01.mp4"
    );
    assert_eq!(
      device_path("My-Pixel-20260829-054000", 11),
      "/sdcard/emufleet/My-Pixel-20260829-054000-part12.mp4"
    );
    assert!(device_path("x", 0).starts_with(DEVICE_STAGING_DIR));
  }

  /// A recording that is one file should not be named as though it were the
  /// first of many.
  #[test]
  fn only_a_chained_recording_gets_a_part_suffix() {
    assert_eq!(segment_suffix(0, false), None);
    assert_eq!(segment_suffix(0, true), Some("part01".to_string()));
    assert_eq!(segment_suffix(9, true), Some("part10".to_string()));
  }

  // -- option validation ---------------------------------------------------

  #[test]
  fn a_zero_length_recording_is_refused_with_the_alternative() {
    let options = RecordingOptions {
      duration_seconds: Some(0),
      ..RecordingOptions::default()
    };
    let error = validate_options(&options, RecordingEngine::Adb).expect_err("refused");
    assert_eq!(error.kind, CaptureErrorKind::Rejected);
    assert!(error.message.contains("until you stop it"), "{error}");
  }

  #[test]
  fn an_absurd_length_is_refused_before_anything_is_spawned() {
    let options = RecordingOptions {
      duration_seconds: Some(MAX_TOTAL_SECONDS + 1),
      ..RecordingOptions::default()
    };
    let error = validate_options(&options, RecordingEngine::Adb).expect_err("refused");
    assert!(error.message.contains("maximum"), "{error}");
  }

  /// `--fps` is not among screenrecord v1.4's flags, and an unrecognised flag
  /// exits 2 with `screenrecord: unrecognized option`. Better to say so than to
  /// let the device say it.
  #[test]
  fn asking_adb_for_a_frame_rate_is_refused_with_the_alternative() {
    let options = RecordingOptions {
      fps: Some(30),
      ..RecordingOptions::default()
    };
    let error = validate_options(&options, RecordingEngine::Adb).expect_err("refused");
    assert!(error.message.contains("console"), "{error}");
    assert!(validate_options(&options, RecordingEngine::Console).is_ok());
  }

  /// The console's own help: "Default is 24 fps, maximum is 60 fps."
  #[test]
  fn a_console_frame_rate_outside_its_own_range_is_refused() {
    for fps in [0, 61, 240] {
      let options = RecordingOptions {
        fps: Some(fps),
        ..RecordingOptions::default()
      };
      let error = validate_options(&options, RecordingEngine::Console).expect_err("refused");
      assert!(error.message.contains("60"), "{fps}: {error}");
    }
  }

  #[test]
  fn the_debug_overlay_is_refused_on_the_engine_that_has_none() {
    let options = RecordingOptions {
      overlay_debug_info: true,
      ..RecordingOptions::default()
    };
    assert!(validate_options(&options, RecordingEngine::Adb).is_ok());
    let error = validate_options(&options, RecordingEngine::Console).expect_err("refused");
    assert!(error.message.contains("overlay"), "{error}");
  }

  #[test]
  fn half_a_size_is_refused_and_a_zero_size_too() {
    let half = RecordingOptions {
      width: Some(1280),
      ..RecordingOptions::default()
    };
    assert!(validate_options(&half, RecordingEngine::Adb).is_err());
    let zero = RecordingOptions {
      width: Some(0),
      height: Some(720),
      ..RecordingOptions::default()
    };
    assert!(validate_options(&zero, RecordingEngine::Adb).is_err());
    let ok = RecordingOptions {
      width: Some(1280),
      height: Some(720),
      ..RecordingOptions::default()
    };
    assert!(validate_options(&ok, RecordingEngine::Adb).is_ok());
  }

  #[test]
  fn a_zero_bit_rate_is_refused() {
    let options = RecordingOptions {
      bit_rate: Some(0),
      ..RecordingOptions::default()
    };
    assert!(validate_options(&options, RecordingEngine::Adb).is_err());
  }

  #[test]
  fn the_defaults_pass_validation_on_both_engines() {
    for engine in [RecordingEngine::Adb, RecordingEngine::Console] {
      assert!(validate_options(&RecordingOptions::default(), engine).is_ok());
    }
  }

  // -- engines -------------------------------------------------------------

  /// Both extensions are the engines' own rules: the console answers
  /// `KO: file must have a .webm extension` for anything else.
  #[test]
  fn each_engine_declares_the_container_it_actually_writes() {
    assert_eq!(RecordingEngine::Adb.extension(), "mp4");
    assert_eq!(RecordingEngine::Console.extension(), "webm");
    assert_eq!(RecordingEngine::default(), RecordingEngine::Adb);
  }

  /// The measured differences, kept where the UI can read them rather than
  /// duplicated in TypeScript.
  #[test]
  fn the_engine_facts_match_what_was_measured() {
    let facts = engine_facts();
    let adb = facts
      .iter()
      .find(|f| f.engine == RecordingEngine::Adb)
      .expect("adb");
    assert_eq!(adb.write_side, WriteSide::Device);
    assert!(!adb.records_audio);
    assert!(adb.concurrent_per_device, "two ran at once on one device");
    assert!(adb.works_on_hardware);
    assert_eq!(adb.default_bit_rate, 20_000_000, "\"Default 20Mbps\"");
    assert_eq!(adb.max_time_limit_seconds, None, "probed, not fixed");
    assert!(!adb.supports_fps);

    let console = facts
      .iter()
      .find(|f| f.engine == RecordingEngine::Console)
      .expect("console");
    assert_eq!(console.write_side, WriteSide::Host);
    assert!(console.records_audio, "the webm carries a Vorbis track");
    assert!(
      !console.concurrent_per_device,
      "a second start answers KO: Recording has already started"
    );
    assert!(!console.works_on_hardware);
    assert_eq!(console.default_bit_rate, 4_000_000, "\"Default 4Mbps\"");
    assert_eq!(console.max_time_limit_seconds, Some(180));
    assert!(console.supports_fps);
    assert!(!console.supports_overlay);
  }

  #[test]
  fn the_engine_facts_serialise_as_camel_case() {
    let json = serde_json::to_value(engine_facts()).expect("serialize");
    assert_eq!(json[0]["engine"], "adb");
    assert_eq!(json[0]["writeSide"], "device");
    assert_eq!(json[1]["recordsAudio"], true);
    assert!(json[0]["maxTimeLimitSeconds"].is_null());
  }

  // -- state ---------------------------------------------------------------

  #[test]
  fn only_the_unfinished_states_count_as_live() {
    assert!(RecordingState::Preparing.is_live());
    assert!(RecordingState::Recording.is_live());
    assert!(RecordingState::Finishing.is_live());
    assert!(!RecordingState::Finished.is_live());
    assert!(!RecordingState::Failed.is_live());
  }

  fn sample(id: &str, state: RecordingState, started_at: &str) -> Recording {
    Recording {
      id: id.to_string(),
      device_id: "d".to_string(),
      device_label: "My Pixel".to_string(),
      avd_name: "emufleet_pixel".to_string(),
      serial: "emulator-5554".to_string(),
      engine: RecordingEngine::Adb,
      state,
      started_at: started_at.to_string(),
      directory: "/out".to_string(),
      plan: plan_segments(Some(60), TimeLimit::Removable),
      facts: None,
      files: vec![RecordingFile {
        index: 1,
        path: "/out/a.mp4".to_string(),
        bytes: 88449,
        requested_seconds: 60,
        encoder: Some(EncoderSummary {
          frames: 9,
          seconds: 3,
        }),
      }],
      width: Some(2424),
      height: Some(1080),
      error: None,
    }
  }

  #[test]
  fn a_recording_totals_the_bytes_of_its_files() {
    let mut recording = sample("a", RecordingState::Finished, "20260829-054000");
    assert_eq!(recording.bytes(), 88449);
    recording.files.push(RecordingFile {
      index: 2,
      path: "/out/b.mp4".to_string(),
      bytes: 1000,
      requested_seconds: 60,
      encoder: None,
    });
    assert_eq!(recording.bytes(), 89449);
  }

  #[test]
  fn a_recording_serialises_with_the_keys_the_ui_reads() {
    let json = serde_json::to_value(sample("a", RecordingState::Recording, "20260829-054000"))
      .expect("serialize");
    assert_eq!(json["deviceLabel"], "My Pixel");
    assert_eq!(json["state"], "recording");
    assert_eq!(json["engine"], "adb");
    assert_eq!(json["startedAt"], "20260829-054000");
    assert_eq!(json["files"][0]["requestedSeconds"], 60);
    assert_eq!(json["files"][0]["encoder"]["frames"], 9);
    assert!(json["error"].is_null());
  }

  /// The registry is a real global, so the tests use ids nothing else will.
  #[test]
  fn the_registry_lists_live_recordings_before_finished_ones() {
    let registry = RecordingRegistry::default();
    for (id, state, at) in [
      (
        "t-finished-old",
        RecordingState::Finished,
        "20260101-000000",
      ),
      ("t-live", RecordingState::Recording, "20260101-000001"),
      (
        "t-finished-new",
        RecordingState::Finished,
        "20260101-000002",
      ),
    ] {
      registry.insert(
        id,
        Arc::new(Entry {
          stop: Arc::new(AtomicBool::new(false)),
          snapshot: Mutex::new(sample(id, state, at)),
          current_remote: Mutex::new(None),
          finished: Arc::new(AtomicBool::new(!state.is_live())),
        }),
      );
    }
    let ids: Vec<String> = registry.list().into_iter().map(|r| r.id).collect();
    assert_eq!(ids, vec!["t-live", "t-finished-new", "t-finished-old"]);
    assert_eq!(registry.live().len(), 1);
  }

  /// A session that records all day must not grow this map for ever, and a live
  /// recording is never pruned.
  #[test]
  fn pruning_keeps_the_newest_finished_recordings_and_every_live_one() {
    let registry = RecordingRegistry::default();
    for n in 0..5 {
      let id = format!("t-prune-{n}");
      registry.insert(
        &id,
        Arc::new(Entry {
          stop: Arc::new(AtomicBool::new(false)),
          snapshot: Mutex::new(sample(
            &id,
            RecordingState::Finished,
            &format!("2026010{n}-000000"),
          )),
          current_remote: Mutex::new(None),
          finished: Arc::new(AtomicBool::new(true)),
        }),
      );
    }
    registry.insert(
      "t-prune-live",
      Arc::new(Entry {
        stop: Arc::new(AtomicBool::new(false)),
        snapshot: Mutex::new(sample(
          "t-prune-live",
          RecordingState::Recording,
          "20260101-000000",
        )),
        current_remote: Mutex::new(None),
        finished: Arc::new(AtomicBool::new(false)),
      }),
    );
    assert_eq!(registry.prune(2), 3);
    let left = registry.list();
    assert_eq!(left.len(), 3);
    assert!(left.iter().any(|r| r.id == "t-prune-live"));
    assert!(left.iter().any(|r| r.id == "t-prune-4"));
    assert!(left.iter().any(|r| r.id == "t-prune-3"));
  }

  #[test]
  fn an_entry_round_trips_its_snapshot_without_holding_a_lock() {
    let entry = Entry {
      stop: Arc::new(AtomicBool::new(false)),
      snapshot: Mutex::new(sample("t-entry", RecordingState::Preparing, "2026")),
      current_remote: Mutex::new(None),
      finished: Arc::new(AtomicBool::new(false)),
    };
    assert_eq!(entry.read().state, RecordingState::Preparing);
    entry.write(|recording| recording.state = RecordingState::Recording);
    assert_eq!(entry.read().state, RecordingState::Recording);
    assert_eq!(entry.remote(), None);
    entry.set_remote(Some("/sdcard/a.mp4".to_string()));
    assert_eq!(entry.remote().as_deref(), Some("/sdcard/a.mp4"));
  }

  // -- options over the wire ----------------------------------------------

  #[test]
  fn the_options_the_frontend_sends_deserialise() {
    let options: RecordingOptions = serde_json::from_str(
      r#"{"engine":"console","durationSeconds":300,"width":1280,"height":720,
          "bitRate":4000000,"fps":30,"displayId":0,"overlayDebugInfo":false,
          "directory":"/tmp/clips"}"#,
    )
    .expect("parse");
    assert_eq!(options.engine, Some(RecordingEngine::Console));
    assert_eq!(options.duration_seconds, Some(300));
    assert_eq!(options.fps, Some(30));
    assert_eq!(options.directory.as_deref(), Some("/tmp/clips"));

    let empty: RecordingOptions = serde_json::from_str("{}").expect("parse");
    assert_eq!(empty, RecordingOptions::default());
    assert_eq!(empty.engine, None);
  }

  #[test]
  fn the_defaults_payload_matches_the_constants_it_documents() {
    let defaults = RecordingDefaults::default();
    assert_eq!(defaults.engine, RecordingEngine::Adb);
    assert_eq!(defaults.time_limit_seconds, 180);
    assert_eq!(defaults.max_total_seconds, MAX_TOTAL_SECONDS);
    assert_eq!(defaults.open_segment_seconds, OPEN_SEGMENT_SECONDS);

    let limits = RecordingLimits::default();
    assert_eq!(limits.console_max_seconds, 180);
    assert_eq!(limits.historic_cap_seconds, 180);
  }

  /// The device-stop hook. Uses the real global registry, so the ids are ones
  /// nothing else will pick, and it must touch neither another device's
  /// recording nor an already-finished one.
  #[test]
  fn a_device_going_away_stops_only_its_own_live_recordings() {
    let mine = "t-device-going-away";
    let theirs = "t-other-device";
    let entries: Vec<(&str, &str, RecordingState)> = vec![
      ("t-stopdev-live-a", mine, RecordingState::Recording),
      ("t-stopdev-live-b", mine, RecordingState::Preparing),
      ("t-stopdev-done", mine, RecordingState::Finished),
      ("t-stopdev-other", theirs, RecordingState::Recording),
    ];
    let mut handles = Vec::new();
    for (id, device, state) in entries {
      let mut recording = sample(id, state, "20260101-000000");
      recording.device_id = device.to_string();
      let entry = Arc::new(Entry {
        stop: Arc::new(AtomicBool::new(false)),
        snapshot: Mutex::new(recording),
        current_remote: Mutex::new(None),
        finished: Arc::new(AtomicBool::new(!state.is_live())),
      });
      registry().insert(id, Arc::clone(&entry));
      handles.push((id, entry));
    }

    assert_eq!(stop_for_device(mine), 2);
    for (id, entry) in &handles {
      let expected = matches!(*id, "t-stopdev-live-a" | "t-stopdev-live-b");
      assert_eq!(
        entry.stop.load(Ordering::SeqCst),
        expected,
        "{id} should{} have been stopped",
        if expected { "" } else { " not" }
      );
    }
    // Idempotent, and nothing left live to stop.
    assert_eq!(stop_for_device("t-device-that-never-existed"), 0);
  }

  #[test]
  fn stopping_an_unknown_recording_says_so_rather_than_panicking() {
    let error =
      tauri::async_runtime::block_on(stop("no-such-recording", None)).expect_err("unknown id");
    assert_eq!(error.kind, CaptureErrorKind::NotFound);
    assert!(error.message.contains("no-such-recording"), "{error}");
  }
}
