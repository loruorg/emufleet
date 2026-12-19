//! Pulling frames off devices, at a rate each device can actually sustain.
//!
//! This is the adb path. A device whose emulator has the gRPC service pushes
//! its frames instead ([`super::push`]); both go through the registry here.
//!
//! # What one frame costs
//!
//! Measured on this machine — platform-tools 36.0.0-13206524, an Android 36
//! `sdk_gphone64_arm64` AVD at 1080x2424:
//!
//! ```text
//! $ time adb -s emulator-5554 exec-out screencap -p > /dev/null
//! real 0.57 / 0.57 / 0.54 / 0.57 / 0.56 s      ← a busy, photographic screen
//! $ adb -s emulator-5554 exec-out screencap -p | wc -c
//! 1395923      (stable across grabs: 1395946, 1395946, 1395946)
//! $ file shot.png
//! PNG image data, 1080 x 2424, 8-bit/color RGBA, non-interlaced
//! ```
//!
//! It is not one number, and pretending otherwise would set the wrong default.
//! Driving this module's own loop against the same device on a flat UI screen
//! gave 135–215 ms and 148–192 KB a frame; the wallpaper above cost 540–780 ms
//! and 1.4 MB. So the cost per frame swings by a factor of five with nothing
//! but the picture, and the worst case — half a second and 1.4 MB — is the one
//! worth designing against: about **1.8 fps for one device**, and less once
//! several compete for the host's CPU and the adb server. So:
//!
//! - the default is [`DEFAULT_TILE_FPS`], because that is roughly what a device
//!   can do, not because it is a nice number;
//! - [`RatePlan`] **backs off** when captures run long instead of queueing more
//!   of them, and every frame event carries the rate actually being achieved;
//! - [`MAX_CONCURRENT_CAPTURES`] caps how many devices capture at once, so a
//!   twenty-device fleet does not put twenty `screencap`s in flight together.
//!
//! `exec-out`, never `shell`, and never `-t`/`-tt`. Measured:
//!
//! ```text
//! adb … exec-out screencap -p  → 1395252 B, "PNG image data, 1080 x 2424"
//! adb … shell -tt screencap -p → 1401116 B, "data"    ← 5864 injected CRs
//! ```
//!
//! `exec-out` can never allocate a pty, and it also **loses the remote exit
//! code and merges the device's stderr into the payload** — so a frame is
//! validated by its own PNG signature ([`crate::adb::shell::require_magic`]),
//! never by a status.
//!
//! Raw `screencap` with no `-p` was measured too — 0.43 s but 10471696 bytes —
//! and rejected: it is 7.5x the bytes over the transport to save 0.14 s of
//! on-device encoding, and it would need a host-side encoder to become an
//! image.
//!
//! # How frames reach the webview
//!
//! Each stream writes to its own Tauri channel as raw bytes ([`super::wire`]),
//! not as base64 inside a JSON event. A frame that is larger than the stream's
//! display size is reduced here first ([`super::scale`]), so a tile does not
//! decode a full-size picture to show a small one. An unchanged screen still
//! sends no pixels: [`Pixels::Unchanged`] when the frame is byte for byte the
//! one already on screen.
//!
//! How much that saves depends entirely on what is on screen, and the honest
//! answer is "sometimes everything, sometimes nothing". Measured over ten
//! consecutive frames on the same device:
//!
//! ```text
//! Settings homepage, untouched   → 9 of 10 suppressed (191414 bytes each)
//! Pixel launcher, untouched      → 0 of 10 suppressed
//!   (the payload alternated 148524 / 148420 bytes: the home screen is never
//!    still, so "idle" is not the same as "unchanged")
//! ```
//!
//! # A stream does not give up while its device is up
//!
//! A capture fails for many short reasons: `adb root` restarts adbd, a
//! snapshot load or a guest reboot drops the transport. The loop retries with
//! a growing wait ([`retry_delay`]) for as long as the device is active, and
//! says so on each failure. It ends only when it is stopped, replaced, or the
//! device is no longer active.

use super::push::PushSource;
use super::rotation::Rotation;
use super::scale::{self, Rgba};
use super::{Geometry, StreamError, from_adb};
use crate::adb::Adb;
use crate::adb::serial::Serial;
use crate::capture::screenshot;
use serde::Serialize;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, Semaphore};

/// The default tile rate. Roughly what one device can sustain: a full
/// `screencap -p` measured 0.54–0.57 s here.
pub const DEFAULT_TILE_FPS: f64 = 2.0;

/// The most a caller may ask for. A gRPC stream meets it (the emulator sends
/// 40 to 60 frames a second); an adb stream backs off to what it can do.
pub const MAX_FPS: f64 = 30.0;

/// The least a caller may ask for: one frame a minute.
pub const MIN_FPS: f64 = 1.0 / 60.0;

/// How many devices may be capturing at the same instant.
///
/// Each capture is a process spawn, an adb transport and a PNG encode on the
/// guest. Letting twenty go at once does not make any of them finish sooner; it
/// makes all of them slower and pins the host's cores.
pub const MAX_CONCURRENT_CAPTURES: usize = 4;

/// How far the planner may stretch an interval when a device cannot keep up.
pub const MAX_BACKOFF_INTERVAL: Duration = Duration::from_secs(10);

/// The wait after the first failed capture. Each further failure doubles it.
pub const RETRY_BASE: Duration = Duration::from_millis(500);

/// The longest wait between two attempts on a device that does not answer.
pub const RETRY_CEILING: Duration = Duration::from_secs(8);

/// How long to wait before the next attempt after `failures` failures in a row.
pub fn retry_delay(failures: u32) -> Duration {
  let doublings = failures.saturating_sub(1).min(16);
  RETRY_BASE
    .saturating_mul(1u32 << doublings)
    .min(RETRY_CEILING)
}
// ---------------------------------------------------------------------------
// Pure: reading a PNG's size
// ---------------------------------------------------------------------------

/// The pixel size of a PNG, from its IHDR chunk.
///
/// The frame's own dimensions are the device's coordinate space — see
/// [`super::Geometry`] for why `wm size` is not — so this runs on every frame
/// and a rotation is picked up the moment it happens.
///
/// The layout, confirmed against a real `screencap -p` capture:
///
/// ```text
/// 00000000: 8950 4e47 0d0a 1a0a  ← signature
///           0000 000d            ← chunk length 13
///           4948 4452            ← "IHDR"
/// 00000010: 0000 0438            ← width  0x438 = 1080
///           0000 0978            ← height 0x978 = 2424
/// ```
/// The size decoding lives in [`crate::capture::screenshot::png_size`], which
/// is the crate's one PNG header reader; this wraps it in the [`Geometry`] a
/// tile works in and drops a size a tile cannot use.
pub fn png_dimensions(bytes: &[u8]) -> Option<Geometry> {
  let (width, height) = screenshot::png_size(bytes)?;
  let geometry = Geometry::new(width, height);
  geometry.is_usable().then_some(geometry)
}

// ---------------------------------------------------------------------------
// Pure: is this the same picture
// ---------------------------------------------------------------------------

/// FNV-1a over a frame, for "is this the same picture as last time".
///
/// A hash rather than keeping the previous frame: 1.4 MB per streamed device
/// held forever is real memory on a twenty-device fleet, and the cost of a
/// 64-bit collision is one skipped frame that the next capture corrects.
pub fn frame_fingerprint(bytes: &[u8]) -> u64 {
  let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
  for byte in bytes {
    hash ^= u64::from(*byte);
    hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
  }
  // Fold the length in, so two different-length payloads that hash alike still
  // differ.
  hash ^= bytes.len() as u64;
  hash
}

// ---------------------------------------------------------------------------
// Pure: rate control
// ---------------------------------------------------------------------------

/// How far above the measured cost of a frame the interval is stretched when a
/// device cannot keep up. A little headroom, so the loop is not permanently on
/// the edge of overrunning again.
const BACKOFF_HEADROOM: f64 = 1.25;

/// How fast a stretched interval walks back toward the target once frames start
/// arriving comfortably again.
const RECOVERY_FACTOR: f64 = 0.8;

/// A frame is "comfortable" when it took no more than this much of the current
/// interval. Recovering on anything less strict oscillates.
const COMFORT_FRACTION: f64 = 0.5;

/// Decides how long to wait before the next capture.
///
/// Pure and tested without a device. The rule is the one thing that matters:
/// **never queue**. If a capture took longer than the interval, the next one
/// starts immediately and the interval itself is widened, so the loop reports
/// an honest lower rate rather than building a backlog it can never drain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RatePlan {
  target: Duration,
  effective: Duration,
  max: Duration,
}

impl RatePlan {
  pub fn new(target: Duration) -> Self {
    Self::with_ceiling(target, MAX_BACKOFF_INTERVAL)
  }

  pub fn with_ceiling(target: Duration, max: Duration) -> Self {
    let target = target.max(Duration::from_millis(1));
    Self {
      target,
      effective: target,
      max: max.max(target),
    }
  }

  /// The interval currently in force.
  pub fn effective(self) -> Duration {
    self.effective
  }

  /// The interval that was asked for.
  pub fn target(self) -> Duration {
    self.target
  }

  /// Frames per second the loop is actually running at.
  pub fn effective_fps(self) -> f64 {
    let secs = self.effective().as_secs_f64();
    if secs <= 0.0 { 0.0 } else { 1.0 / secs }
  }

  /// True while the device is not keeping up with what was asked for.
  pub fn is_backed_off(self) -> bool {
    self.effective > self.target
  }

  /// Point the plan at a new target rate, keeping any backoff that is still
  /// justified.
  pub fn retarget(&mut self, target: Duration) {
    let target = target.max(Duration::from_millis(1));
    if target == self.target {
      return;
    }
    self.target = target;
    self.max = self.max.max(target);
    // A faster target is a fresh request, so give the device the benefit of the
    // doubt and let the next observation re-establish any backoff. A slower one
    // simply raises the floor.
    self.effective = self.effective.clamp(target, self.max);
    if self.effective < target {
      self.effective = target;
    }
  }

  /// Record how long a frame took, and return how long to wait before the next.
  pub fn observe(&mut self, cost: Duration) -> Duration {
    if cost > self.effective {
      let stretched = cost.mul_f64(BACKOFF_HEADROOM);
      self.effective = stretched.clamp(self.target, self.max);
    } else if cost.as_secs_f64() <= self.effective.as_secs_f64() * COMFORT_FRACTION
      && self.effective > self.target
    {
      let relaxed = self.effective.mul_f64(RECOVERY_FACTOR);
      self.effective = relaxed.max(self.target);
    }
    self.effective.saturating_sub(cost)
  }
}

/// Turn a frames-per-second request into an interval, refusing what cannot be
/// delivered.
pub fn interval_for_fps(fps: f64) -> Result<Duration, StreamError> {
  if !fps.is_finite() || fps <= 0.0 {
    return Err(StreamError::rejected(
      "A frame rate has to be a positive number of frames per second.",
    ));
  }
  if fps > MAX_FPS {
    return Err(StreamError::rejected(format!(
      "{fps} fps is more than a live screen can use. {MAX_FPS} fps is the ceiling."
    )));
  }
  if fps < MIN_FPS {
    return Err(StreamError::rejected(format!(
      "{fps} fps is slower than one frame a minute, which is not a live tile."
    )));
  }
  Ok(Duration::from_secs_f64(1.0 / fps))
}

// ---------------------------------------------------------------------------
// What a stream sends
// ---------------------------------------------------------------------------

/// Names one stream. A new stream for the same device gets a new id, so a
/// frame from the stream it replaced can never pass as a current one.
pub type StreamId = u32;

/// The pixels of one frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pixels {
  /// The screen is byte for byte the last one sent. Keep showing it.
  Unchanged,
  /// The capture as it came from the device. Its size is the frame's.
  Png(Vec<u8>),
  /// The capture reduced to the stream's display size.
  Rgba(Rgba),
}

/// One captured frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
  pub stream_id: StreamId,
  /// Rises by one for each capture in this stream, failures included.
  pub seq: u32,
  /// The device's screen size, rotated as the device is. Input maps through
  /// this, not through the size of the pixels.
  pub source: Geometry,
  pub pixels: Pixels,
  /// Size of the captured PNG in bytes, sent even when the pixels are not.
  pub byte_len: usize,
  /// How long the `screencap` itself took.
  pub capture_ms: u64,
  /// How long this device waited for a capture slot before that.
  ///
  /// Separated on purpose: a high number here means the fleet is saturated, not
  /// that this device is slow, and the two need different answers.
  pub wait_ms: u64,
  /// The rate the loop is actually achieving, which is the number worth showing.
  pub effective_fps: f64,
  /// The rate that was asked for.
  pub requested_fps: f64,
  /// True while the device is not keeping up with `requested_fps` and the
  /// planner has widened the interval.
  pub backed_off: bool,
}

/// A capture that did not produce a frame. The stream tries again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameProblem {
  pub device_id: String,
  pub stream_id: StreamId,
  pub seq: u32,
  /// What was attempted and what the tool said.
  pub message: String,
  pub consecutive_failures: u32,
  /// When the next attempt starts.
  pub retry_in_ms: u64,
}

/// Why a stream ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StopReason {
  /// Someone called `stop_device_stream`, or the app is shutting down.
  Requested,
  /// A new stream for the same device took its place.
  Replaced,
  /// The device is no longer active, so there is nothing to capture.
  DeviceStopped,
}

/// The end of a stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamStopped {
  pub device_id: String,
  pub stream_id: StreamId,
  pub frames: u64,
  pub reason: StopReason,
  /// The last failure, when the device stopped while captures failed.
  pub detail: Option<String>,
}

/// Where frames go.
///
/// A trait rather than a channel, so the whole capture loop can be driven
/// in a test with no Tauri runtime and no emulator.
pub trait FrameSink: Send + Sync + 'static {
  fn frame(&self, frame: Frame);
  fn problem(&self, event: FrameProblem);
  fn stopped(&self, event: StreamStopped);
}

/// Answers whether the device a stream captures is still active.
pub type Liveness = Arc<dyn Fn() -> bool + Send + Sync>;

// ---------------------------------------------------------------------------
// Where frames come from
// ---------------------------------------------------------------------------

/// The future a [`FrameSource`] returns.
///
/// Spelled out rather than written as `async fn` in the trait, because an
/// `async fn` in a trait is not object safe and the registry stores
/// `Arc<dyn FrameSource>` so that a fake can be swapped in for tests.
pub type CaptureFuture<'a> =
  Pin<Box<dyn Future<Output = Result<Vec<u8>, StreamError>> + Send + 'a>>;

/// Something that can produce one PNG frame from a device.
pub trait FrameSource: Send + Sync + 'static {
  fn capture(&self) -> CaptureFuture<'_>;
}

/// Frames from `adb exec-out screencap -p`.
///
/// The capture itself is [`crate::capture::screenshot::screencap`], which is
/// the crate's only `screencap`: one place knows how to ask a device for a
/// picture and, more importantly, how to tell whether it got one. `exec-out`
/// reports success for a failed capture, so that check is the part that must
/// never drift between the one-off screenshot path and this one.
pub struct AdbFrameSource {
  device_id: String,
  adb: Adb,
  serial: Serial,
}

impl AdbFrameSource {
  pub fn new(device_id: String, adb: Adb, serial: Serial) -> Self {
    Self {
      device_id,
      adb,
      serial,
    }
  }

  async fn capture_png(&self) -> Result<Vec<u8>, StreamError> {
    screenshot::screencap(&self.adb, &self.serial, None)
      .await
      .map_err(|error| match error {
        screenshot::ScreencapError::Adb(e) | screenshot::ScreencapError::NotAnImage(e) => {
          from_adb(&self.device_id, "screencap", e)
        }
        truncated @ screenshot::ScreencapError::Truncated { .. } => StreamError::device(
          &self.device_id,
          "screencap",
          format!("{truncated} The device may have rebooted or the transport dropped mid-frame."),
        ),
      })
  }
}

impl FrameSource for AdbFrameSource {
  fn capture(&self) -> CaptureFuture<'_> {
    Box::pin(self.capture_png())
  }
}

// ---------------------------------------------------------------------------
// What the fleet knows about screen sizes
// ---------------------------------------------------------------------------

/// The last known screen size of each device.
///
/// Filled from every captured frame, so it tracks a rotation within one frame
/// interval. It is what lets a tap be placed on a device that is not currently
/// streaming, without asking `wm size` — which does not track rotation at all.
///
/// A gRPC frame also says how it is turned from the touch panel
/// ([`super::push`]), and that turn is kept with the size, so a touch on that
/// frame needs no rotation read.
#[derive(Default)]
pub struct GeometryCache {
  inner: Mutex<HashMap<String, Learned>>,
}

struct Learned {
  geometry: Geometry,
  turn: Option<Rotation>,
  at: Instant,
}

impl GeometryCache {
  /// The remembered size, if it was learned recently enough to trust.
  pub fn get(&self, device_id: &str, max_age: Duration) -> Option<Geometry> {
    let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
    let learned = inner.get(device_id)?;
    (learned.at.elapsed() <= max_age).then_some(learned.geometry)
  }

  /// The turn from a frame of this size to the touch panel, when the frame
  /// said it and was learned recently enough to trust.
  pub fn turn(&self, device_id: &str, screen: Geometry, max_age: Duration) -> Option<Rotation> {
    let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
    let learned = inner.get(device_id)?;
    (learned.geometry == screen && learned.at.elapsed() <= max_age)
      .then_some(learned.turn)
      .flatten()
  }

  /// Remember the size of a frame that does not say its turn.
  pub fn put(&self, device_id: &str, geometry: Geometry) {
    self.learn(device_id, geometry, None);
  }

  /// Remember the size of a frame and its turn from the touch panel.
  pub fn put_turned(&self, device_id: &str, geometry: Geometry, turn: Rotation) {
    self.learn(device_id, geometry, Some(turn));
  }

  fn learn(&self, device_id: &str, geometry: Geometry, turn: Option<Rotation>) {
    let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
    inner.insert(
      device_id.to_string(),
      Learned {
        geometry,
        turn,
        at: Instant::now(),
      },
    );
  }

  pub fn forget(&self, device_id: &str) {
    let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
    inner.remove(device_id);
  }
}

/// The process-wide geometry cache.
pub fn geometry_cache() -> &'static GeometryCache {
  static CACHE: OnceLock<GeometryCache> = OnceLock::new();
  CACHE.get_or_init(GeometryCache::default)
}

/// How stale a remembered screen size may be before it is re-measured.
///
/// A rotation invalidates it, and a tap placed with a stale portrait size on a
/// device now in landscape lands nowhere near where the user clicked.
pub const GEOMETRY_MAX_AGE: Duration = Duration::from_secs(3);

// ---------------------------------------------------------------------------
// The registry
// ---------------------------------------------------------------------------

/// One device's live stream, as seen from outside the loop.
pub(super) struct StreamState {
  pub(super) device_id: String,
  pub(super) stream_id: StreamId,
  /// Read at the top of every cycle, so `set_stream_rate` retunes a running
  /// loop rather than restarting it.
  pub(super) interval_ms: AtomicU64,
  /// The largest picture the webview shows for this stream, in pixels. A
  /// larger frame is reduced to fit. `None` sends every frame at full size.
  pub(super) max: Option<Geometry>,
  /// Set once, by whoever ends the stream first.
  stop: Mutex<Option<StopReason>>,
  /// Woken when the rate changes or a stop is requested, so a loop sleeping
  /// out a slow interval reacts immediately instead of at the end of it.
  pub(super) wake: Notify,
  pub(super) frames: AtomicU64,
  started: Instant,
}

impl StreamState {
  pub(super) fn new(device_id: &str, interval: Duration, max: Option<Geometry>) -> Self {
    Self {
      device_id: device_id.to_string(),
      stream_id: next_stream_id(),
      interval_ms: AtomicU64::new(millis_of(interval)),
      max: max.filter(|size| size.is_usable()),
      stop: Mutex::new(None),
      wake: Notify::new(),
      frames: AtomicU64::new(0),
      started: Instant::now(),
    }
  }

  pub(super) fn stop_reason(&self) -> Option<StopReason> {
    *self.stop.lock().unwrap_or_else(|e| e.into_inner())
  }

  /// The interval asked for now.
  pub(super) fn interval(&self) -> Duration {
    Duration::from_millis(self.interval_ms.load(Ordering::Relaxed))
  }

  /// Ask the loop to end. The first reason given is the one it reports.
  pub(super) fn request_stop(&self, reason: StopReason) {
    {
      let mut stop = self.stop.lock().unwrap_or_else(|e| e.into_inner());
      stop.get_or_insert(reason);
    }
    self.wake.notify_waiters();
  }
}

fn next_stream_id() -> StreamId {
  static NEXT: AtomicU32 = AtomicU32::new(1);
  NEXT.fetch_add(1, Ordering::Relaxed)
}

/// What a running stream looks like to the frontend.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamStatus {
  /// The label of the window that reads the stream.
  pub window: String,
  pub device_id: String,
  pub stream_id: StreamId,
  pub requested_fps: f64,
  pub frames: u64,
  pub running_secs: u64,
  /// The screen size last seen, when one has been.
  pub geometry: Option<Geometry>,
}

/// Where a stream's frames come from.
pub enum Feed {
  /// Captured on a timer: adb `screencap`.
  Pull(Arc<dyn FrameSource>),
  /// Sent by the emulator when the screen changes: gRPC.
  Push(Arc<dyn PushSource>),
}

/// What a new stream needs besides its device id.
pub struct StreamPlan {
  pub interval: Duration,
  /// The largest picture the webview shows, in pixels.
  pub max: Option<Geometry>,
  pub feed: Feed,
  pub sink: Arc<dyn FrameSink>,
  pub alive: Liveness,
}

/// Which stream: one per window and device, so two windows can show the same
/// device, and a window that loads again stops only its own streams.
type StreamKey = (String, String);

fn key(window: &str, device_id: &str) -> StreamKey {
  (window.to_string(), device_id.to_string())
}

/// Every device currently being streamed, by the window that reads it.
pub struct FrameStreams {
  streams: Mutex<HashMap<StreamKey, Arc<StreamState>>>,
  captures: Arc<Semaphore>,
}

impl Default for FrameStreams {
  fn default() -> Self {
    Self::with_capacity(MAX_CONCURRENT_CAPTURES)
  }
}

impl FrameStreams {
  pub fn with_capacity(concurrent_captures: usize) -> Self {
    Self {
      streams: Mutex::new(HashMap::new()),
      captures: Arc::new(Semaphore::new(concurrent_captures.max(1))),
    }
  }

  /// Every running stream.
  pub fn list(&self) -> Vec<StreamStatus> {
    let states: Vec<(String, Arc<StreamState>)> = self
      .lock()
      .iter()
      .map(|((window, _), state)| (window.clone(), Arc::clone(state)))
      .collect();
    let mut out: Vec<StreamStatus> = states
      .iter()
      .map(|(window, state)| StreamStatus {
        window: window.clone(),
        device_id: state.device_id.clone(),
        stream_id: state.stream_id,
        requested_fps: fps_from_millis(state.interval_ms.load(Ordering::Relaxed)),
        frames: state.frames.load(Ordering::Relaxed),
        running_secs: state.started.elapsed().as_secs(),
        geometry: geometry_cache().get(&state.device_id, GEOMETRY_MAX_AGE),
      })
      .collect();
    out.sort_by(|a, b| (&a.window, &a.device_id).cmp(&(&b.window, &b.device_id)));
    out
  }

  /// Retune a running stream. `false` when it is not running.
  pub fn set_rate(&self, window: &str, device_id: &str, interval: Duration) -> bool {
    let state = self.lock().get(&key(window, device_id)).map(Arc::clone);
    match state {
      Some(state) => {
        state
          .interval_ms
          .store(millis_of(interval), Ordering::Relaxed);
        // A faster rate must take effect now, not after the old sleep ends.
        state.wake.notify_waiters();
        true
      }
      None => false,
    }
  }

  /// Stop one window's stream of a device. `false` when it was not running.
  ///
  /// The entry is removed and the loop is asked to stop; the loop sends its
  /// own [`StreamStopped`] when it notices.
  pub fn stop(&self, window: &str, device_id: &str) -> bool {
    let state = self.lock().remove(&key(window, device_id));
    match state {
      Some(state) => {
        state.request_stop(StopReason::Requested);
        true
      }
      None => false,
    }
  }

  /// Stop every window's stream of a device, for a device that stops.
  pub fn stop_device(&self, device_id: &str) -> usize {
    self.stop_where(|(_, device)| device == device_id)
  }

  /// Stop every stream a window reads, for a window that loads again or
  /// closes.
  pub fn stop_window(&self, window: &str) -> usize {
    self.stop_where(|(owner, _)| owner == window)
  }

  /// Stop every stream, returning how many were running. For app exit.
  pub fn stop_all(&self) -> usize {
    self.stop_where(|_| true)
  }

  fn stop_where(&self, matches: impl Fn(&StreamKey) -> bool) -> usize {
    let states: Vec<Arc<StreamState>> = {
      let mut streams = self.lock();
      let keys: Vec<StreamKey> = streams.keys().filter(|k| matches(k)).cloned().collect();
      keys
        .iter()
        .filter_map(|stream| streams.remove(stream))
        .collect()
    };
    for state in &states {
      state.request_stop(StopReason::Requested);
    }
    states.len()
  }

  /// Start streaming a device to a window, and return the new stream's id.
  ///
  /// The loop is spawned onto the async runtime; nothing blocks here. A
  /// stream already running for the device in that window is replaced: the
  /// webview that asks for a new one has a new channel and can no longer read
  /// the old one.
  pub fn start(&'static self, window: &str, device_id: &str, plan: StreamPlan) -> StreamId {
    let state = Arc::new(StreamState::new(device_id, plan.interval, plan.max));
    let replaced = self
      .lock()
      .insert(key(window, device_id), Arc::clone(&state));
    if let Some(old) = replaced {
      old.request_stop(StopReason::Replaced);
    }

    let stream_id = state.stream_id;
    let permits = Arc::clone(&self.captures);
    // `self` is `&'static`, so the task cleans up the registry it was started
    // from. Reaching for the global `streams()` here instead would clean up the
    // wrong one the moment a second registry existed.
    let registry: &'static Self = self;
    tokio::spawn(async move {
      match plan.feed {
        Feed::Pull(source) => run_stream(state, source, plan.sink, plan.alive, permits).await,
        Feed::Push(source) => {
          super::push::run(state, source, plan.sink, plan.alive, super::push::KEEPALIVE).await
        }
      }
      // The loop owns the end of its own life: whether it was stopped or its
      // device went away, the entry goes here so the id can be started again.
      registry.forget_finished();
    });
    stream_id
  }

  fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<StreamKey, Arc<StreamState>>> {
    self.streams.lock().unwrap_or_else(|e| e.into_inner())
  }

  /// Drop entries whose loop has been asked to end.
  ///
  /// Called by a loop as it exits. It cannot simply remove its own id: a
  /// *new* stream for the same device may have been started in between, and
  /// removing that one would leave a running loop with no way to be stopped.
  fn forget_finished(&self) {
    self.lock().retain(|_, state| state.stop_reason().is_none());
  }
}

/// The process-wide stream registry.
///
/// A singleton rather than Tauri state, for the same reason the console pool
/// is: the device-stop path has to be able to stop a device's stream from code
/// that holds no `AppHandle`.
pub fn streams() -> &'static FrameStreams {
  static STREAMS: OnceLock<FrameStreams> = OnceLock::new();
  STREAMS.get_or_init(FrameStreams::default)
}

fn millis_of(interval: Duration) -> u64 {
  interval.as_millis().min(u128::from(u64::MAX)) as u64
}

fn fps_from_millis(millis: u64) -> f64 {
  if millis == 0 {
    return 0.0;
  }
  1000.0 / millis as f64
}

// ---------------------------------------------------------------------------
// The capture loop
// ---------------------------------------------------------------------------

/// The pixels to send for a captured PNG: as they are when they fit `max`,
/// else decoded and reduced to fit.
async fn pixels_for(
  bytes: Vec<u8>,
  source: Geometry,
  max: Option<Geometry>,
) -> Result<Pixels, String> {
  let Some(max) = max else {
    return Ok(Pixels::Png(bytes));
  };
  let target = scale::fit_within(source, max);
  if target == source {
    return Ok(Pixels::Png(bytes));
  }
  tokio::task::spawn_blocking(move || {
    let decoded = scale::decode_png(&bytes)?;
    Ok(Pixels::Rgba(scale::downscale(&decoded, target)))
  })
  .await
  .map_err(|error| format!("the frame could not be reduced: {error}"))?
}

/// Drive one device's stream until it is stopped or its device goes away.
///
/// Kept free of the registry and of Tauri so that the whole loop — rate
/// control, backoff, unchanged-frame suppression, the retries — can be driven
/// end to end in a test against a fake source and a `Vec` sink.
async fn run_stream(
  state: Arc<StreamState>,
  source: Arc<dyn FrameSource>,
  sink: Arc<dyn FrameSink>,
  alive: Liveness,
  permits: Arc<Semaphore>,
) {
  let mut plan = RatePlan::new(Duration::from_millis(
    state.interval_ms.load(Ordering::Relaxed),
  ));
  let mut seq: u32 = 0;
  let mut failures: u32 = 0;
  let mut last_fingerprint: Option<u64> = None;
  let mut last_problem: Option<String> = None;

  while state.stop_reason().is_none() {
    plan.retarget(Duration::from_millis(
      state.interval_ms.load(Ordering::Relaxed),
    ));

    let queued = Instant::now();
    let Ok(permit) = Arc::clone(&permits).acquire_owned().await else {
      // The semaphore is only ever closed on shutdown.
      break;
    };
    let waited = queued.elapsed();
    let started = Instant::now();
    let captured = source.capture().await;
    let capture_time = started.elapsed();
    drop(permit);

    seq = seq.wrapping_add(1);
    let outcome = match captured {
      Ok(bytes) => frame_from(&state, &mut last_fingerprint, bytes).await,
      Err(error) => Err(error.to_string()),
    };
    match outcome {
      Ok((pixels, source_size, byte_len)) => {
        failures = 0;
        last_problem = None;
        state.frames.fetch_add(1, Ordering::Relaxed);
        sink.frame(Frame {
          stream_id: state.stream_id,
          seq,
          source: source_size,
          pixels,
          byte_len,
          capture_ms: capture_time.as_millis() as u64,
          wait_ms: waited.as_millis() as u64,
          effective_fps: plan.effective_fps(),
          requested_fps: 1.0 / plan.target().as_secs_f64(),
          backed_off: plan.is_backed_off(),
        });
      }
      Err(message) => {
        if !alive() {
          last_problem = Some(message);
          state.request_stop(StopReason::DeviceStopped);
          break;
        }
        failures = failures.saturating_add(1);
        // A new picture must be sent after the failure, even if it matches
        // the last one: the webview may have marked the old one stale.
        last_fingerprint = None;
        let retry = retry_delay(failures);
        sink.problem(FrameProblem {
          device_id: state.device_id.clone(),
          stream_id: state.stream_id,
          seq,
          message: message.clone(),
          consecutive_failures: failures,
          retry_in_ms: retry.as_millis() as u64,
        });
        last_problem = Some(message);
        tokio::select! {
          () = tokio::time::sleep(retry) => {}
          () = state.wake.notified() => {}
        }
        continue;
      }
    }

    // The cost of a frame is the wait plus the capture: when the fleet is
    // saturated, backing off is the right answer, and pretending the wait was
    // free would keep every device asking for slots it cannot get.
    let delay = plan.observe(waited + capture_time);
    if delay.is_zero() {
      continue;
    }
    tokio::select! {
      () = tokio::time::sleep(delay) => {}
      () = state.wake.notified() => {}
    }
  }

  let reason = state.stop_reason().unwrap_or(StopReason::Requested);
  sink.stopped(StreamStopped {
    device_id: state.device_id.clone(),
    stream_id: state.stream_id,
    frames: state.frames.load(Ordering::Relaxed),
    reason,
    detail: (reason == StopReason::DeviceStopped)
      .then_some(last_problem)
      .flatten(),
  });
  if reason != StopReason::Replaced {
    geometry_cache().forget(&state.device_id);
  }
}

/// Turn one capture into what the sink gets: the pixels, the device's screen
/// size and the PNG's size. A payload with no PNG header is a failure.
async fn frame_from(
  state: &StreamState,
  last_fingerprint: &mut Option<u64>,
  bytes: Vec<u8>,
) -> Result<(Pixels, Geometry, usize), String> {
  let source = png_dimensions(&bytes).ok_or_else(|| {
    format!(
      "screencap on {} returned something that is not a PNG",
      state.device_id
    )
  })?;
  geometry_cache().put(&state.device_id, source);
  let byte_len = bytes.len();
  let fingerprint = frame_fingerprint(&bytes);
  if *last_fingerprint == Some(fingerprint) {
    return Ok((Pixels::Unchanged, source, byte_len));
  }
  let pixels = pixels_for(bytes, source, state.max).await?;
  *last_fingerprint = Some(fingerprint);
  Ok((pixels, source, byte_len))
}
#[cfg(test)]
mod tests {
  use super::*;
  // The PNG constants and the completeness check are
  // `crate::capture::screenshot`'s — this module holds only the `Geometry`
  // wrapper — so the tests below exercise them through their real home.
  use crate::adb::shell::PNG_MAGIC;
  use crate::capture::screenshot::{PNG_IEND, is_complete_png};
  use std::sync::atomic::AtomicUsize;

  // -- PNG geometry -------------------------------------------------------

  fn png_header(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = PNG_MAGIC.to_vec();
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
    bytes
  }

  /// A whole PNG: a header, some pixel data, and the closing chunk.
  fn whole_png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = png_header(width, height);
    bytes.extend_from_slice(b"...IDAT...");
    bytes.extend_from_slice(PNG_IEND);
    bytes
  }

  /// The exact first 24 bytes of a real `exec-out screencap -p` capture from
  /// this machine, byte for byte.
  #[test]
  fn a_real_screencap_header_yields_the_real_screen_size() {
    let bytes: [u8; 24] = [
      0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
      0x52, 0x00, 0x00, 0x04, 0x38, 0x00, 0x00, 0x09, 0x78,
    ];
    assert_eq!(png_dimensions(&bytes), Some(Geometry::new(1080, 2424)));
  }

  /// A rotated device produces a landscape frame, and that is exactly how the
  /// rotation is noticed.
  #[test]
  fn a_landscape_frame_reads_as_landscape() {
    assert_eq!(
      png_dimensions(&png_header(2424, 1080)),
      Some(Geometry::new(2424, 1080))
    );
    assert_eq!(
      png_dimensions(&png_header(720, 1600)),
      Some(Geometry::new(720, 1600))
    );
  }

  /// `exec-out` merges the device's stderr into the payload and exits 0, so
  /// anything that is not a PNG has to be refused rather than measured.
  #[test]
  fn anything_that_is_not_a_png_has_no_dimensions() {
    assert_eq!(png_dimensions(b""), None);
    assert_eq!(
      png_dimensions(b"screencap: failed to take screenshot"),
      None
    );
    assert_eq!(png_dimensions(&PNG_MAGIC[..4]), None);
    // Right signature, truncated before the size fields.
    assert_eq!(png_dimensions(&png_header(10, 10)[..20]), None);
    // Right signature, wrong first chunk.
    let mut wrong_chunk = png_header(10, 10);
    wrong_chunk[12..16].copy_from_slice(b"IDAT");
    assert_eq!(png_dimensions(&wrong_chunk), None);
    // Right chunk name, wrong declared length.
    let mut wrong_length = png_header(10, 10);
    wrong_length[8..12].copy_from_slice(&14u32.to_be_bytes());
    assert_eq!(png_dimensions(&wrong_length), None);
    // A zero dimension is not a frame anything can be mapped onto.
    assert_eq!(png_dimensions(&png_header(0, 100)), None);
    assert_eq!(png_dimensions(&png_header(100, 0)), None);
  }

  /// The trailer is the real bytes off two `screencap -p` files on this
  /// machine: `tail -c 12 shot.png | xxd` → `0000 0000 4945 4e44 ae42 6082`.
  /// Kept here as well as in `capture::screenshot` because a tile is the caller
  /// that would silently draw a half-frame if it ever changed.
  #[test]
  fn the_png_trailer_is_the_real_one() {
    assert_eq!(
      PNG_IEND,
      &[
        0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82
      ]
    );
    assert_eq!(PNG_IEND.len(), 12);
  }

  /// The failure this catches: `exec-out` gives no exit code, so a capture cut
  /// short still starts with a perfectly good signature and header, and a tile
  /// would draw the top half of a screen rather than report anything wrong.
  #[test]
  fn a_png_that_stops_early_is_not_a_complete_frame() {
    let whole = whole_png(1080, 2424);
    assert!(is_complete_png(&whole));

    for cut in [1usize, 5, 12, 20] {
      let short = &whole[..whole.len() - cut];
      assert!(
        !is_complete_png(short),
        "a frame missing its last {cut} bytes must not pass"
      );
      // …and the header still parses, which is exactly why the signature check
      // on its own is not enough.
      assert_eq!(png_dimensions(short), Some(Geometry::new(1080, 2424)));
    }
  }

  /// `exec-out` folds the device's stderr into the payload, so a failure
  /// message that happens to end in the right twelve bytes must not pass as a
  /// picture. This is why the shared check reads the header as well as the
  /// trailer.
  #[test]
  fn a_payload_with_a_trailer_but_no_header_is_not_a_frame_either() {
    assert!(!is_complete_png(PNG_IEND));
    let mut text = b"screencap: failed to take screenshot".to_vec();
    text.extend_from_slice(PNG_IEND);
    assert!(!is_complete_png(&text));
    assert!(!is_complete_png(&[]));
  }

  // -- fingerprints -------------------------------------------------------

  #[test]
  fn a_fingerprint_changes_when_any_byte_does() {
    let base = vec![1u8, 2, 3, 4, 5];
    let mut changed = base.clone();
    changed[3] = 9;
    assert_eq!(frame_fingerprint(&base), frame_fingerprint(&base.clone()));
    assert_ne!(frame_fingerprint(&base), frame_fingerprint(&changed));
    // A trailing byte must matter as much as a leading one.
    let mut longer = base.clone();
    longer.push(0);
    assert_ne!(frame_fingerprint(&base), frame_fingerprint(&longer));
    assert_ne!(frame_fingerprint(&[]), frame_fingerprint(&[0]));
  }

  // -- rate control -------------------------------------------------------

  #[test]
  fn a_device_that_keeps_up_waits_out_the_rest_of_its_interval() {
    let mut plan = RatePlan::new(Duration::from_millis(500));
    let delay = plan.observe(Duration::from_millis(200));
    assert_eq!(delay, Duration::from_millis(300));
    assert_eq!(plan.effective(), Duration::from_millis(500));
    assert!(!plan.is_backed_off());
    assert!((plan.effective_fps() - 2.0).abs() < 1e-9);
  }

  /// The rule the whole design rests on: a capture that overran does **not**
  /// queue another one immediately and forever. The interval widens instead.
  #[test]
  fn an_overrunning_device_backs_off_instead_of_queueing() {
    let mut plan = RatePlan::new(Duration::from_millis(500));
    let delay = plan.observe(Duration::from_millis(900));
    assert_eq!(
      delay,
      Duration::from_millis(225),
      "900ms * 1.25 headroom = 1125ms interval, minus the 900 already spent"
    );
    assert_eq!(plan.effective(), Duration::from_millis(1125));
    assert!(plan.is_backed_off());
    assert!(plan.effective_fps() < 1.0);
  }

  #[test]
  fn backoff_is_capped_so_a_hung_device_does_not_stop_forever() {
    let mut plan = RatePlan::with_ceiling(Duration::from_millis(500), Duration::from_secs(2));
    plan.observe(Duration::from_secs(30));
    assert_eq!(plan.effective(), Duration::from_secs(2));
  }

  #[test]
  fn a_recovered_device_walks_back_to_the_rate_that_was_asked_for() {
    let mut plan = RatePlan::new(Duration::from_millis(500));
    plan.observe(Duration::from_millis(2000));
    assert!(plan.effective() > Duration::from_millis(500));
    // Comfortable frames pull the interval back down, one step at a time.
    for _ in 0..30 {
      plan.observe(Duration::from_millis(50));
    }
    assert_eq!(plan.effective(), Duration::from_millis(500));
    assert!(!plan.is_backed_off());
  }

  /// Recovery must not oscillate: a frame that only just fits is not evidence
  /// the device can go faster.
  #[test]
  fn a_frame_that_only_just_fits_does_not_trigger_recovery() {
    let mut plan = RatePlan::new(Duration::from_millis(500));
    plan.observe(Duration::from_millis(1000));
    let stretched = plan.effective();
    plan.observe(stretched - Duration::from_millis(1));
    assert_eq!(plan.effective(), stretched, "it barely fit; hold the rate");
  }

  #[test]
  fn retargeting_raises_the_floor_without_throwing_away_a_justified_backoff() {
    let mut plan = RatePlan::new(Duration::from_millis(500));
    plan.observe(Duration::from_millis(1000));
    let backed_off = plan.effective();
    // Ask for something slower than the backoff: the slower rate wins.
    plan.retarget(Duration::from_secs(5));
    assert_eq!(plan.effective(), Duration::from_secs(5));
    assert_eq!(plan.target(), Duration::from_secs(5));
    // Ask for something faster: the backoff stands until re-measured.
    plan.retarget(Duration::from_millis(200));
    assert!(plan.effective() >= Duration::from_millis(200));
    assert!(plan.effective() <= backed_off.max(Duration::from_secs(5)));
  }

  #[test]
  fn a_zero_interval_can_never_be_asked_for() {
    let plan = RatePlan::new(Duration::ZERO);
    assert_eq!(plan.effective(), Duration::from_millis(1));
    assert!(plan.effective_fps() > 0.0);
  }

  #[test]
  fn a_frame_rate_becomes_an_interval_or_an_explanation() {
    assert_eq!(
      interval_for_fps(2.0).expect("2 fps"),
      Duration::from_millis(500)
    );
    assert_eq!(
      interval_for_fps(DEFAULT_TILE_FPS).expect("default"),
      Duration::from_millis(500)
    );
    assert!(interval_for_fps(MAX_FPS).is_ok());
    let error = interval_for_fps(60.0).expect_err("too fast");
    assert!(error.to_string().contains("ceiling"), "{error}");
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
      assert!(interval_for_fps(bad).is_err(), "{bad} must be refused");
    }
    assert!(
      interval_for_fps(1.0 / 3600.0).is_err(),
      "an hour is not live"
    );
  }

  // -- the loop -----------------------------------------------------------

  /// A source that hands out a scripted list of results, then repeats the last.
  struct ScriptedSource {
    frames: Mutex<Vec<Result<Vec<u8>, StreamError>>>,
    calls: AtomicUsize,
  }

  impl ScriptedSource {
    fn new(frames: Vec<Result<Vec<u8>, StreamError>>) -> Arc<Self> {
      Arc::new(Self {
        frames: Mutex::new(frames),
        calls: AtomicUsize::new(0),
      })
    }
  }

  impl FrameSource for ScriptedSource {
    fn capture(&self) -> CaptureFuture<'_> {
      let index = self.calls.fetch_add(1, Ordering::SeqCst);
      let frames = self.frames.lock().unwrap_or_else(|e| e.into_inner());
      let result = match frames.get(index).or_else(|| frames.last()) {
        Some(Ok(bytes)) => Ok(bytes.clone()),
        Some(Err(error)) => Err(error.clone()),
        None => Err(StreamError::rejected("no scripted frames")),
      };
      Box::pin(async move { result })
    }
  }

  #[derive(Default)]
  struct RecordingSink {
    frames: Mutex<Vec<Frame>>,
    problems: Mutex<Vec<FrameProblem>>,
    stopped: Mutex<Vec<StreamStopped>>,
  }

  impl RecordingSink {
    fn frames(&self) -> Vec<Frame> {
      self
        .frames
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    }

    fn problems(&self) -> Vec<FrameProblem> {
      self
        .problems
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    }

    fn stopped(&self) -> Vec<StreamStopped> {
      self
        .stopped
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    }
  }

  impl FrameSink for RecordingSink {
    fn frame(&self, frame: Frame) {
      self
        .frames
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(frame);
    }

    fn problem(&self, event: FrameProblem) {
      self
        .problems
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(event);
    }

    fn stopped(&self, event: StreamStopped) {
      self
        .stopped
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(event);
    }
  }

  /// Wait until `ready` answers true, or give up after a generous deadline.
  ///
  /// Waiting on the condition, not a fixed sleep, keeps these tests
  /// deterministic under load without making them slow.
  async fn wait_until(ready: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
      if ready() {
        return true;
      }
      tokio::time::sleep(Duration::from_millis(5)).await;
    }
    ready()
  }

  fn state_for(device_id: &str, interval: Duration) -> Arc<StreamState> {
    Arc::new(StreamState::new(device_id, interval, None))
  }

  fn always_alive() -> Liveness {
    Arc::new(|| true)
  }

  fn frame_bytes(width: u32, height: u32, tag: u8) -> Vec<u8> {
    let mut bytes = png_header(width, height);
    bytes.push(tag);
    bytes
  }

  /// Run a stream on a spawned task, wait for `ready`, then stop it the way
  /// `FrameStreams::stop` does.
  async fn run_until(
    state: Arc<StreamState>,
    source: Arc<dyn FrameSource>,
    alive: Liveness,
    ready: impl Fn(&RecordingSink) -> bool,
  ) -> Arc<RecordingSink> {
    let sink = Arc::new(RecordingSink::default());
    let runner = {
      let state = Arc::clone(&state);
      let sink: Arc<dyn FrameSink> = sink.clone();
      tokio::spawn(async move {
        run_stream(state, source, sink, alive, Arc::new(Semaphore::new(1))).await
      })
    };
    assert!(
      wait_until(|| ready(&sink)).await,
      "the stream never got there"
    );
    state.request_stop(StopReason::Requested);
    runner.await.expect("loop joins");
    sink
  }

  #[tokio::test]
  async fn the_loop_emits_frames_with_the_size_and_a_rising_sequence() {
    let source = ScriptedSource::new(vec![
      Ok(frame_bytes(1080, 2424, 1)),
      Ok(frame_bytes(1080, 2424, 2)),
      Ok(frame_bytes(1080, 2424, 3)),
    ]);
    let state = state_for("dev-1", Duration::from_millis(5));
    let stream_id = state.stream_id;
    let sink = run_until(state, source, always_alive(), |sink| {
      sink.frames().len() >= 3
    })
    .await;

    let frames = sink.frames();
    assert_eq!(frames[0].source, Geometry::new(1080, 2424));
    assert!(matches!(frames[0].pixels, Pixels::Png(_)));
    for (index, frame) in frames.iter().enumerate() {
      assert_eq!(
        frame.seq,
        index as u32 + 1,
        "sequence numbers must not skip"
      );
      assert_eq!(frame.stream_id, stream_id);
    }
    let stopped = sink.stopped();
    assert_eq!(stopped.len(), 1);
    assert_eq!(stopped[0].reason, StopReason::Requested);
    assert_eq!(stopped[0].stream_id, stream_id);
    assert!(stopped[0].frames >= 3);
  }

  /// Two streams never share an id, so a frame from a replaced stream can be
  /// told apart from a current one even though both start at sequence 1.
  #[test]
  fn every_stream_gets_its_own_id() {
    let a = StreamState::new("dev-1", Duration::from_millis(5), None);
    let b = StreamState::new("dev-1", Duration::from_millis(5), None);
    assert_ne!(a.stream_id, b.stream_id);
  }

  /// The bandwidth saver: a screen that has not changed sends no pixels, but
  /// the tile still hears that it is live.
  #[tokio::test]
  async fn an_unchanged_screen_sends_no_pixels() {
    let source = ScriptedSource::new(vec![Ok(frame_bytes(1080, 2424, 1))]);
    let state = state_for("dev-1", Duration::from_millis(5));
    let sink = run_until(state, source, always_alive(), |sink| {
      sink.frames().len() >= 3
    })
    .await;

    let frames = sink.frames();
    assert!(
      matches!(frames[0].pixels, Pixels::Png(_)),
      "the first frame is new"
    );
    assert!(
      frames[1..].iter().all(|f| f.pixels == Pixels::Unchanged),
      "an identical frame must not be sent again"
    );
    assert!(
      frames[1].byte_len > 0,
      "the size is still reported so the UI can show the cost"
    );
  }

  /// The audit's U3: five failures used to end a stream for good, and a
  /// guest reboot or `adb root` is more than five failures. Now the loop keeps
  /// trying while the device is up, with a growing wait, and recovers.
  #[tokio::test]
  async fn a_stream_retries_while_the_device_is_up_and_recovers() {
    let mut script: Vec<Result<Vec<u8>, StreamError>> = (0..6)
      .map(|_| Err(StreamError::device("dev-1", "screencap", "device offline")))
      .collect();
    script.push(Ok(frame_bytes(1080, 2424, 1)));
    let source = ScriptedSource::new(script);
    let state = state_for("dev-1", Duration::from_millis(1));
    // Six retries at the real backoff would take seconds; the wake makes the
    // loop skip each wait, as a rate change would.
    let waker = Arc::clone(&state);
    let poke = tokio::spawn(async move {
      loop {
        waker.wake.notify_waiters();
        tokio::time::sleep(Duration::from_millis(2)).await;
      }
    });
    let sink = run_until(state, source, always_alive(), |sink| {
      !sink.frames().is_empty()
    })
    .await;
    poke.abort();

    let problems = sink.problems();
    assert_eq!(problems.len(), 6);
    assert_eq!(problems[0].consecutive_failures, 1);
    assert_eq!(problems[5].consecutive_failures, 6);
    assert_eq!(problems[0].retry_in_ms, 500);
    assert!(
      problems[0].message.contains("device offline"),
      "{problems:?}"
    );
    assert_eq!(sink.stopped()[0].reason, StopReason::Requested);
  }

  /// A failure on a device that is no longer active ends the stream, and
  /// says what the last capture said.
  #[tokio::test]
  async fn a_stream_ends_when_its_device_is_no_longer_active() {
    let source = ScriptedSource::new(vec![Err(StreamError::device(
      "dev-1",
      "screencap",
      "device offline",
    ))]);
    let sink = Arc::new(RecordingSink::default());
    let state = state_for("dev-1", Duration::from_millis(1));
    run_stream(
      Arc::clone(&state),
      source,
      sink.clone(),
      Arc::new(|| false),
      Arc::new(Semaphore::new(1)),
    )
    .await;

    assert!(sink.problems().is_empty());
    let stopped = sink.stopped();
    assert_eq!(stopped[0].reason, StopReason::DeviceStopped);
    assert!(
      stopped[0]
        .detail
        .as_deref()
        .expect("a reason")
        .contains("device offline")
    );
  }

  #[test]
  fn the_retry_wait_doubles_up_to_its_ceiling() {
    assert_eq!(retry_delay(1), Duration::from_millis(500));
    assert_eq!(retry_delay(2), Duration::from_secs(1));
    assert_eq!(retry_delay(4), Duration::from_secs(4));
    assert_eq!(retry_delay(5), RETRY_CEILING);
    assert_eq!(retry_delay(u32::MAX), RETRY_CEILING);
  }

  /// The frame is where the screen size comes from, so a rotation is picked up
  /// without asking `wm size` — which does not track it.
  #[tokio::test]
  async fn a_rotation_is_noticed_from_the_frame_itself() {
    let source = ScriptedSource::new(vec![
      Ok(frame_bytes(1080, 2424, 1)),
      Ok(frame_bytes(2424, 1080, 2)),
    ]);
    let state = state_for("dev-rotate", Duration::from_millis(2));
    let sink = run_until(state, source, always_alive(), |sink| {
      sink.frames().len() >= 2
    })
    .await;

    let frames = sink.frames();
    assert_eq!(frames[0].source, Geometry::new(1080, 2424));
    assert_eq!(frames[1].source, Geometry::new(2424, 1080));
  }

  /// A payload that is not a PNG is a failed capture, not a frame of no size.
  #[tokio::test]
  async fn a_payload_that_is_not_a_png_is_a_problem() {
    let source = ScriptedSource::new(vec![Ok(b"not a png at all".to_vec())]);
    let state = state_for("dev-odd", Duration::from_millis(2));
    let sink = run_until(state, source, always_alive(), |sink| {
      !sink.problems().is_empty()
    })
    .await;
    assert!(sink.frames().is_empty());
    assert!(sink.problems()[0].message.contains("not a PNG"));
  }

  /// A stream with a display size sends a frame larger than it reduced, and
  /// keeps the device's own size for input.
  #[tokio::test]
  async fn a_frame_larger_than_the_display_is_reduced() {
    let mut pixels = Vec::new();
    for _ in 0..(40 * 80) {
      pixels.extend_from_slice(&[200, 100, 50, 255]);
    }
    let mut png = Vec::new();
    {
      let mut encoder = png::Encoder::new(&mut png, 40, 80);
      encoder.set_color(png::ColorType::Rgba);
      encoder.set_depth(png::BitDepth::Eight);
      let mut writer = encoder.write_header().expect("header");
      writer.write_image_data(&pixels).expect("data");
    }
    let source = ScriptedSource::new(vec![Ok(png)]);
    let state = Arc::new(StreamState::new(
      "dev-small",
      Duration::from_millis(2),
      Some(Geometry::new(10, 10)),
    ));
    let sink = run_until(state, source, always_alive(), |sink| {
      !sink.frames().is_empty()
    })
    .await;

    let frame = &sink.frames()[0];
    assert_eq!(frame.source, Geometry::new(40, 80));
    let Pixels::Rgba(rgba) = &frame.pixels else {
      panic!("a large frame must be reduced");
    };
    assert_eq!(rgba.size, Geometry::new(5, 10));
    assert_eq!(&rgba.pixels[..4], &[200, 100, 50, 255]);
  }

  /// A rate change has to take effect while the loop is asleep, not after the
  /// old interval finally elapses.
  #[tokio::test]
  async fn raising_the_rate_wakes_a_sleeping_loop() {
    let source = ScriptedSource::new(vec![Ok(frame_bytes(100, 100, 1))]);
    let sink = Arc::new(RecordingSink::default());
    // Ten seconds between frames: without the wake, the second frame would
    // arrive long after this test.
    let state = state_for("dev-slow", Duration::from_secs(10));

    let runner = {
      let state = Arc::clone(&state);
      let sink: Arc<dyn FrameSink> = sink.clone();
      tokio::spawn(async move {
        run_stream(
          state,
          source,
          sink,
          always_alive(),
          Arc::new(Semaphore::new(1)),
        )
        .await
      })
    };
    assert!(
      wait_until(|| !sink.frames().is_empty()).await,
      "the first frame never arrived"
    );
    assert_eq!(sink.frames().len(), 1, "one frame, then a long sleep");

    state.interval_ms.store(5, Ordering::Relaxed);
    state.wake.notify_waiters();
    assert!(
      wait_until(|| sink.frames().len() > 1).await,
      "the loop should have woken and re-captured instead of sleeping out 10 s"
    );

    state.request_stop(StopReason::Requested);
    runner.await.expect("loop joins");
  }

  /// The concurrency cap is the difference between a fleet and a fork bomb.
  #[tokio::test]
  async fn no_more_than_the_permitted_number_of_captures_run_at_once() {
    struct CountingSource {
      live: Arc<AtomicUsize>,
      peak: Arc<AtomicUsize>,
    }

    impl FrameSource for CountingSource {
      fn capture(&self) -> CaptureFuture<'_> {
        let live = Arc::clone(&self.live);
        let peak = Arc::clone(&self.peak);
        Box::pin(async move {
          let now = live.fetch_add(1, Ordering::SeqCst) + 1;
          peak.fetch_max(now, Ordering::SeqCst);
          tokio::time::sleep(Duration::from_millis(20)).await;
          live.fetch_sub(1, Ordering::SeqCst);
          Ok(png_header(10, 10))
        })
      }
    }

    let live = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let permits = Arc::new(Semaphore::new(2));
    let mut states = Vec::new();
    let mut runners = Vec::new();
    for index in 0..8 {
      let state = state_for(&format!("dev-{index}"), Duration::from_millis(1));
      let source = Arc::new(CountingSource {
        live: Arc::clone(&live),
        peak: Arc::clone(&peak),
      });
      let sink: Arc<dyn FrameSink> = Arc::new(RecordingSink::default());
      let permits = Arc::clone(&permits);
      states.push(Arc::clone(&state));
      runners.push(tokio::spawn(async move {
        run_stream(state, source, sink, always_alive(), permits).await
      }));
    }
    assert!(
      wait_until(|| peak.load(Ordering::SeqCst) >= 2).await,
      "both permits were never in use at once"
    );
    for state in &states {
      state.request_stop(StopReason::Requested);
    }
    for runner in runners {
      runner.await.expect("loop joins");
    }
    assert!(
      peak.load(Ordering::SeqCst) <= 2,
      "{} captures were in flight at once with 2 permits",
      peak.load(Ordering::SeqCst)
    );
  }

  // -- the registry -------------------------------------------------------

  #[test]
  fn the_registry_starts_empty_and_reports_unknown_devices_honestly() {
    let registry = FrameStreams::with_capacity(2);
    assert!(registry.list().is_empty());
    assert!(
      !registry.stop("main", "nobody"),
      "stopping nothing is not a success"
    );
    assert!(
      !registry.set_rate("main", "nobody", Duration::from_millis(100)),
      "retuning nothing is not a success"
    );
    assert_eq!(registry.stop_all(), 0);
    assert!(registry.list().is_empty());
  }

  /// U2: a second start for the same device replaces the first, and the
  /// first one ends as replaced, not as stopped by the user.
  #[tokio::test]
  async fn a_new_stream_replaces_the_running_one() {
    let registry: &'static FrameStreams = Box::leak(Box::new(FrameStreams::with_capacity(1)));
    let plan = |sink: Arc<RecordingSink>| StreamPlan {
      interval: Duration::from_millis(5),
      max: None,
      feed: Feed::Pull(ScriptedSource::new(vec![Ok(frame_bytes(10, 10, 1))])),
      sink,
      alive: always_alive(),
    };
    let first_sink = Arc::new(RecordingSink::default());
    let first = registry.start("main", "dev-1", plan(Arc::clone(&first_sink)));
    let second_sink = Arc::new(RecordingSink::default());
    let second = registry.start("main", "dev-1", plan(Arc::clone(&second_sink)));
    assert_ne!(first, second);

    assert!(wait_until(|| !first_sink.stopped().is_empty()).await);
    assert_eq!(first_sink.stopped()[0].reason, StopReason::Replaced);
    let listed = registry.list();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].stream_id, second);
    assert!(registry.stop("main", "dev-1"));
    assert!(wait_until(|| !second_sink.stopped().is_empty()).await);
  }

  /// Two windows show the same device, each on its own stream. A window
  /// that closes stops only its own; a device that stops ends both.
  #[tokio::test]
  async fn each_window_has_its_own_stream_of_a_device() {
    let registry: &'static FrameStreams = Box::leak(Box::new(FrameStreams::with_capacity(2)));
    let plan = |sink: Arc<RecordingSink>| StreamPlan {
      interval: Duration::from_millis(5),
      max: None,
      feed: Feed::Pull(ScriptedSource::new(vec![Ok(frame_bytes(10, 10, 1))])),
      sink,
      alive: always_alive(),
    };
    let main_sink = Arc::new(RecordingSink::default());
    let window_sink = Arc::new(RecordingSink::default());
    registry.start("main", "dev-1", plan(Arc::clone(&main_sink)));
    registry.start("device-dev-1", "dev-1", plan(Arc::clone(&window_sink)));
    registry.start(
      "device-dev-1",
      "dev-2",
      plan(Arc::new(RecordingSink::default())),
    );
    assert_eq!(
      registry.list().len(),
      3,
      "no window replaced another's stream"
    );

    assert_eq!(registry.stop_window("device-dev-1"), 2);
    assert!(wait_until(|| !window_sink.stopped().is_empty()).await);
    assert!(
      main_sink.stopped().is_empty(),
      "the main window kept its stream"
    );
    assert_eq!(registry.list()[0].window, "main");

    registry.start("fleet", "dev-1", plan(Arc::new(RecordingSink::default())));
    assert_eq!(registry.stop_device("dev-1"), 2);
    assert!(registry.list().is_empty());
  }

  #[test]
  fn a_geometry_is_remembered_and_expires() {
    let cache = GeometryCache::default();
    assert_eq!(cache.get("dev-1", Duration::from_secs(10)), None);
    cache.put("dev-1", Geometry::new(1080, 2424));
    assert_eq!(
      cache.get("dev-1", Duration::from_secs(10)),
      Some(Geometry::new(1080, 2424))
    );
    // A stale reading is worse than none: a portrait size on a device now in
    // landscape puts every tap in the wrong place.
    assert_eq!(cache.get("dev-1", Duration::ZERO), None);
    cache.forget("dev-1");
    assert_eq!(cache.get("dev-1", Duration::from_secs(10)), None);
  }

  #[test]
  fn a_turn_is_kept_only_for_the_frame_size_it_came_with() {
    let cache = GeometryCache::default();
    let landscape = Geometry::new(2400, 1080);
    let long = Duration::from_secs(10);
    cache.put("dev-1", landscape);
    assert_eq!(cache.turn("dev-1", landscape, long), None);
    cache.put_turned("dev-1", landscape, Rotation::R270);
    assert_eq!(cache.turn("dev-1", landscape, long), Some(Rotation::R270));
    assert_eq!(cache.turn("dev-1", Geometry::new(1080, 2400), long), None);
    assert_eq!(cache.turn("dev-1", landscape, Duration::ZERO), None);
  }

  #[test]
  fn an_interval_converts_back_to_the_rate_it_came_from() {
    assert!((fps_from_millis(500) - 2.0).abs() < 1e-9);
    assert!((fps_from_millis(125) - 8.0).abs() < 1e-9);
    assert_eq!(fps_from_millis(0), 0.0);
    assert_eq!(millis_of(Duration::from_millis(500)), 500);
  }

  #[test]
  fn a_stopped_event_carries_a_reason_the_frontend_can_branch_on() {
    let json = serde_json::to_value(StreamStopped {
      device_id: "dev-1".to_string(),
      stream_id: 4,
      frames: 42,
      reason: StopReason::DeviceStopped,
      detail: Some("device offline".to_string()),
    })
    .expect("encode");
    assert_eq!(json["reason"], "deviceStopped");
    assert_eq!(json["streamId"], 4);
    assert_eq!(json["frames"], 42);
    assert_eq!(json["detail"], "device offline");
  }
}
