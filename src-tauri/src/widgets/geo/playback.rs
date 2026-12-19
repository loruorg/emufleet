//! The playback engine: one task per playing route, and the registry that
//! owns them.
//!
//! The engine owns only timing, state and delivery. The samples come from
//! [`super::route::plan`], and the time each one is due from
//! [`super::schedule`]. The engine reaches the device through the [`FixSink`]
//! trait, so the tests can watch what it would have sent without an emulator.

use super::preview::{self, MAX_PREVIEW_POINTS, PathPoint, RoutePreview};
use super::route::{
  Bounds, MAX_SPEED_MULTIPLIER, MIN_SPEED_MULTIPLIER, Plan, PlaybackOptions, Route, RouteFormat,
  RoutePoint, RouteSample, plan, tick_for,
};
use super::schedule::{Schedule, Step};
use super::{Coordinate, Fix, GeoError, GeoErrorKind};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::Instant;

/// The Tauri event a playing route emits on every tick and on every state
/// change. Payload: [`RouteProgress`].
pub const EVENT_ROUTE_PROGRESS: &str = "geo-route-progress";

/// Consecutive delivery failures tolerated before playback gives up.
///
/// One `geo fix` lost to a busy console is nothing; five in a row means the
/// emulator has gone. Stopping then, with the console's own words attached,
/// beats hammering a dead port for the rest of a two-hour route.
const MAX_CONSECUTIVE_FAILURES: u32 = 5;

/// The shortest time a fix send may take. At 10x a tick is 100 ms, which a
/// busy host can miss with a healthy console, and a missed deadline counts as
/// a failure.
const MIN_SEND_DEADLINE: Duration = Duration::from_millis(250);

/// How long the one fix that a seek sends may take while the route does not
/// play. A person waits for it, so it gets the time of a normal command.
const SEEK_DEADLINE: Duration = Duration::from_secs(5);

/// How long a fix send may take before playback goes on without it: about one
/// tick. A console that does not answer then holds a position for about one
/// tick, not for the console's own 30 s timeout.
pub fn send_deadline(tick: Duration) -> Duration {
  tick.max(MIN_SEND_DEADLINE)
}

// ---------------------------------------------------------------------------
// Playback state
// ---------------------------------------------------------------------------

/// Where a device's route currently is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlaybackState {
  /// Loaded, and no task plays it. At the start, or where a seek put it. A
  /// stop rewinds to here.
  Idle,
  Playing,
  /// Held at its current sample. `play` resumes from here.
  Paused,
  /// Ran off the end without looping.
  Finished,
}

impl PlaybackState {
  fn code(self) -> u8 {
    match self {
      Self::Idle => 0,
      Self::Playing => 1,
      Self::Paused => 2,
      Self::Finished => 3,
    }
  }

  fn from_code(code: u8) -> Self {
    match code {
      1 => Self::Playing,
      2 => Self::Paused,
      3 => Self::Finished,
      _ => Self::Idle,
    }
  }
}

/// What a route amounts to, for a UI that has to describe it before it plays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteSummary {
  /// Changes on each load. A UI reads the preview again when it changes.
  pub id: u64,
  #[serde(default)]
  pub name: Option<String>,
  #[serde(default)]
  pub source: Option<String>,
  pub format: RouteFormat,
  pub point_count: usize,
  pub sample_count: usize,
  pub distance_metres: f64,
  pub duration_seconds: f64,
  #[serde(default)]
  pub bounds: Option<Bounds>,
  /// True when the document's own timestamps set the pace.
  pub timed: bool,
  pub first: Coordinate,
  pub last: Coordinate,
  /// Non-fatal problems found while reading the document. See
  /// [`Route::warnings`].
  #[serde(default)]
  pub warnings: Vec<String>,
}

/// The whole of a device's playback state, as the UI sees it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteStatus {
  pub device_id: String,
  pub state: PlaybackState,
  pub route: RouteSummary,
  /// Index of the next sample to be sent.
  pub index: usize,
  pub total: usize,
  pub elapsed_seconds: f64,
  pub total_seconds: f64,
  pub speed_multiplier: f64,
  pub looping: bool,
  /// How many times the route has restarted. 0 on the first pass.
  pub lap: u32,
  /// Where the marker is now: the last sample sent, or the first when nothing
  /// has been sent yet.
  pub current: Option<RouteSample>,
}

/// One tick of a playing route, emitted on [`EVENT_ROUTE_PROGRESS`]. A seek
/// that sends a fix while the route does not play emits one too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteProgress {
  pub device_id: String,
  /// The [`RouteSummary::id`] of the route this tick belongs to.
  pub route_id: u64,
  pub state: PlaybackState,
  /// Index of the sample this event describes.
  pub index: usize,
  pub total: usize,
  pub elapsed_seconds: f64,
  pub total_seconds: f64,
  pub latitude: f64,
  pub longitude: f64,
  #[serde(default)]
  pub altitude: Option<f64>,
  /// Host-side only; see [`RouteSample::bearing_degrees`].
  pub bearing_degrees: f64,
  pub speed_mps: f64,
  pub speed_knots: f64,
  pub lap: u32,
  pub speed_multiplier: f64,
  /// Set when this tick could not be delivered. Playback keeps going until
  /// [`MAX_CONSECUTIVE_FAILURES`] in a row, then stops with the last message
  /// still attached.
  #[serde(default)]
  pub error: Option<String>,
}

// ---------------------------------------------------------------------------
// Delivery
// ---------------------------------------------------------------------------

/// Where a planned fix is delivered.
///
/// A trait rather than a direct call into [`crate::console`] so the engine can
/// be tested for real — timing, pausing, looping, failure handling — with a
/// recorder in place of an emulator. The real implementation lives in
/// `commands::geo`, which is also the only place that knows about Tauri.
///
/// The boxed future is deliberate: an `async fn` in a trait is not object safe,
/// and the engine has to hold this behind a `dyn`.
pub trait FixSink: Send + Sync + 'static {
  /// Send one fix. A send that takes longer than `deadline` must give up and
  /// return an error, so a console that does not answer cannot hold the
  /// route.
  fn send(
    &self,
    fix: Fix,
    deadline: Duration,
  ) -> Pin<Box<dyn Future<Output = Result<(), GeoError>> + Send + '_>>;
}

/// Where progress goes. Synchronous, because emitting a Tauri event is.
pub trait ProgressSink: Send + Sync + 'static {
  fn emit(&self, progress: &RouteProgress);
}

// ---------------------------------------------------------------------------
// The engine
// ---------------------------------------------------------------------------

/// The next sample to send and a count of seeks, as one value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cursor {
  index: usize,
  seeks: u32,
}

impl Cursor {
  fn pack(self) -> u64 {
    // An index is at most `MAX_SAMPLES`, far below 2^32.
    (u64::from(self.seeks) << 32) | (self.index as u64 & 0xffff_ffff)
  }

  fn unpack(word: u64) -> Self {
    Self {
      index: (word & 0xffff_ffff) as usize,
      seeks: (word >> 32) as u32,
    }
  }
}

/// The [`Cursor`] in one atomic word.
///
/// One word, because the task must never read a new index with an old seek
/// count, or the reverse: it would keep the schedule of the old position and
/// skip or repeat samples. A compare-and-exchange on the whole word also fails
/// after any seek, a seek to the same sample included.
#[derive(Debug, Default)]
struct Position(AtomicU64);

impl Position {
  fn load(&self) -> Cursor {
    Cursor::unpack(self.0.load(Ordering::SeqCst))
  }

  /// Move from `from` to `index`. False when a seek or a stop moved the
  /// cursor first; that move wins.
  fn advance(&self, from: Cursor, index: usize) -> bool {
    let to = Cursor {
      index,
      seeks: from.seeks,
    };
    self
      .0
      .compare_exchange(from.pack(), to.pack(), Ordering::SeqCst, Ordering::SeqCst)
      .is_ok()
  }

  /// Move to `index` and count a seek.
  fn seek(&self, index: usize) {
    self.0.update(Ordering::SeqCst, Ordering::SeqCst, |word| {
      let seeks = Cursor::unpack(word).seeks.wrapping_add(1);
      Cursor { index, seeks }.pack()
    });
  }
}

/// The mutable half of a device's playback, shared with its running task.
///
/// Every field is an atomic, so the registry lock is never held across an
/// `.await` and a status read never blocks a tick. The only coordination that
/// needs more is waking a paused task, which is what [`Notify`] is for.
#[derive(Debug)]
struct Control {
  state: AtomicU8,
  position: Position,
  lap: AtomicU32,
  /// The speed multiplier, in thousandths, so it fits an atomic.
  speed_milli: AtomicU32,
  looping: AtomicBool,
  /// Bumped whenever a running task must abandon its loop: a stop, a reload, a
  /// device going away. A task compares this against the value it started with
  /// and exits when they differ, which is what makes "stop then immediately
  /// play again" safe — the old task cannot outlive the new one and interleave
  /// its fixes.
  generation: AtomicU64,
  wake: Notify,
}

impl Control {
  fn new(options: &PlaybackOptions) -> Self {
    Self {
      state: AtomicU8::new(PlaybackState::Idle.code()),
      position: Position::default(),
      lap: AtomicU32::new(0),
      speed_milli: AtomicU32::new(milli(options.speed_multiplier)),
      looping: AtomicBool::new(options.looping),
      generation: AtomicU64::new(1),
      wake: Notify::new(),
    }
  }

  fn state(&self) -> PlaybackState {
    PlaybackState::from_code(self.state.load(Ordering::SeqCst))
  }

  fn set_state(&self, state: PlaybackState) {
    self.state.store(state.code(), Ordering::SeqCst);
  }

  fn multiplier(&self) -> f64 {
    f64::from(self.speed_milli.load(Ordering::SeqCst)) / 1000.0
  }

  fn tick(&self) -> Duration {
    tick_for(self.multiplier())
  }

  /// Retire any running task and park at the start.
  fn cancel(&self) {
    self.generation.fetch_add(1, Ordering::SeqCst);
    self.set_state(PlaybackState::Idle);
    self.position.seek(0);
    self.lap.store(0, Ordering::SeqCst);
    self.wake.notify_one();
  }
}

fn milli(multiplier: f64) -> u32 {
  let clamped = if multiplier.is_finite() {
    multiplier.clamp(MIN_SPEED_MULTIPLIER, MAX_SPEED_MULTIPLIER)
  } else {
    1.0
  };
  (clamped * 1000.0).round() as u32
}

/// The fix that puts a device on a sample.
fn fix_for(sample: &RouteSample, satellites: u8) -> Fix {
  Fix {
    latitude: sample.latitude,
    longitude: sample.longitude,
    altitude: sample.altitude,
    satellites: Some(satellites),
    speed_knots: Some(sample.speed_knots),
  }
}

/// One device's loaded route.
struct Entry {
  id: u64,
  route: Arc<Route>,
  plan: Arc<Plan>,
  options: PlaybackOptions,
  control: Arc<Control>,
  /// The path made short, once per load. See [`RoutePreview`].
  preview: Vec<PathPoint>,
}

impl Entry {
  fn summary(&self) -> RouteSummary {
    let points = &self.route.points;
    RouteSummary {
      id: self.id,
      name: self.route.name.clone(),
      source: self.route.source.clone(),
      format: self.route.format,
      point_count: points.len(),
      sample_count: self.plan.samples.len(),
      distance_metres: self.plan.distance_metres,
      duration_seconds: self.plan.total_seconds,
      bounds: self.route.bounds(),
      timed: self.plan.timed,
      first: points
        .first()
        .map_or_else(|| Coordinate::new(0.0, 0.0), RoutePoint::coordinate),
      last: points
        .last()
        .map_or_else(|| Coordinate::new(0.0, 0.0), RoutePoint::coordinate),
      warnings: self.route.warnings.clone(),
    }
  }

  fn status(&self, device_id: &str) -> RouteStatus {
    let cursor = self.control.position.load().index;
    let samples = &self.plan.samples;
    // The marker sits on the sample last sent, which is the one before the
    // cursor. At the very start nothing has been sent, so show the first.
    let shown = cursor
      .saturating_sub(1)
      .min(samples.len().saturating_sub(1));
    let current = samples.get(shown).copied();
    RouteStatus {
      device_id: device_id.to_string(),
      state: self.control.state(),
      route: self.summary(),
      index: cursor,
      total: samples.len(),
      elapsed_seconds: current.map_or(0.0, |sample| sample.offset_seconds),
      total_seconds: self.plan.total_seconds,
      speed_multiplier: self.control.multiplier(),
      looping: self.control.looping.load(Ordering::SeqCst),
      lap: self.control.lap.load(Ordering::SeqCst),
      current,
    }
  }
}

/// Every device's loaded route, and the tasks playing them.
///
/// Locking follows [`crate::console::pool`]: the registry is a
/// `std::sync::Mutex` that is taken, used and dropped synchronously inside a
/// single function, so no guard can cross an `.await` and
/// `clippy::await_holding_lock` fails the build if that ever changes. The
/// running task holds only `Arc`s, never the lock.
#[derive(Default)]
pub struct Players {
  registry: Mutex<HashMap<String, Entry>>,
  /// The last route id given out. See [`RouteSummary::id`].
  loads: AtomicU64,
}

impl Players {
  /// Plan a route for a device, replacing anything already loaded.
  ///
  /// Any playback already running for that device is cancelled first: the
  /// alternative is a task ticking through a plan nobody can see any more.
  pub fn load(
    &self,
    device_id: &str,
    route: Route,
    options: PlaybackOptions,
  ) -> Result<RouteStatus, GeoError> {
    let plan = plan(&route, &options)?;
    let entry = Entry {
      id: self.loads.fetch_add(1, Ordering::SeqCst) + 1,
      preview: preview::downsample(&route.points, MAX_PREVIEW_POINTS),
      route: Arc::new(route),
      plan: Arc::new(plan),
      options,
      control: Arc::new(Control::new(&options)),
    };
    let status = entry.status(device_id);
    let mut registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(previous) = registry.get(device_id) {
      previous.control.cancel();
    }
    registry.insert(device_id.to_string(), entry);
    Ok(status)
  }

  /// The status of a device's route, or `None` when none is loaded.
  pub fn status(&self, device_id: &str) -> Option<RouteStatus> {
    let registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
    registry.get(device_id).map(|entry| entry.status(device_id))
  }

  /// The loaded route's path, made short, or `None` when none is loaded.
  pub fn preview(&self, device_id: &str) -> Option<RoutePreview> {
    let registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
    registry.get(device_id).map(|entry| RoutePreview {
      route_id: entry.id,
      points: entry.preview.clone(),
    })
  }

  /// Start, or resume from a pause.
  ///
  /// Calling this on a route that is already playing is a successful no-op
  /// rather than an error: two clicks on a play button must not produce a
  /// failure dialog, and must certainly not start a second task.
  ///
  /// # Runtime
  ///
  /// Spawns onto the ambient Tokio runtime, so it must be called from inside
  /// one. Every caller is an `async` Tauri command, which always is.
  pub fn play(
    &self,
    device_id: &str,
    fixes: Arc<dyn FixSink>,
    progress: Arc<dyn ProgressSink>,
  ) -> Result<RouteStatus, GeoError> {
    // Everything needed by the task is cloned out under the lock and the guard
    // is dropped before anything is spawned.
    let (control, plan, options, route_id, status) = {
      let registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
      let entry = registry.get(device_id).ok_or_else(|| no_route(device_id))?;
      (
        Arc::clone(&entry.control),
        Arc::clone(&entry.plan),
        entry.options,
        entry.id,
        entry.status(device_id),
      )
    };

    match control.state() {
      PlaybackState::Playing => return Ok(status),
      PlaybackState::Paused => {
        // A task is still parked on the wake signal; just release it.
        control.set_state(PlaybackState::Playing);
        control.wake.notify_one();
        return Ok(self.status(device_id).unwrap_or(status));
      }
      PlaybackState::Finished => {
        control.position.seek(0);
        control.lap.store(0, Ordering::SeqCst);
      }
      PlaybackState::Idle => {}
    }

    // A fresh generation, so any task still unwinding from a previous run
    // cannot deliver another fix.
    let generation = control.generation.fetch_add(1, Ordering::SeqCst) + 1;
    control.set_state(PlaybackState::Playing);

    let device = device_id.to_string();
    let task_control = Arc::clone(&control);
    tokio::spawn(async move {
      run(RunArgs {
        device_id: device,
        route_id,
        plan,
        options,
        control: task_control,
        generation,
        fixes,
        progress,
      })
      .await;
    });

    Ok(self.status(device_id).unwrap_or(status))
  }

  /// Hold the route where it is. Resuming continues from the same sample.
  pub fn pause(&self, device_id: &str) -> Result<RouteStatus, GeoError> {
    let control = self.control_for(device_id)?;
    if control.state() == PlaybackState::Playing {
      control.set_state(PlaybackState::Paused);
      control.wake.notify_one();
    }
    self.status(device_id).ok_or_else(|| no_route(device_id))
  }

  /// Stop and rewind to the start. The route stays loaded.
  pub fn stop(&self, device_id: &str) -> Result<RouteStatus, GeoError> {
    let control = self.control_for(device_id)?;
    control.cancel();
    self.status(device_id).ok_or_else(|| no_route(device_id))
  }

  /// Move a loaded route to sample `index`, playing or not.
  ///
  /// While the route plays, its task sends that sample at once and goes on
  /// from there. While it does not play, the sample is sent here, once, so the
  /// device and the marker agree, and the send is reported on the progress
  /// event like a tick. A finished route becomes idle, so `play` starts from
  /// the new position.
  pub async fn seek(
    &self,
    device_id: &str,
    index: usize,
    fixes: &dyn FixSink,
    progress: &dyn ProgressSink,
  ) -> Result<RouteStatus, GeoError> {
    let (control, plan, options, route_id) = {
      let registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
      let entry = registry.get(device_id).ok_or_else(|| no_route(device_id))?;
      (
        Arc::clone(&entry.control),
        Arc::clone(&entry.plan),
        entry.options,
        entry.id,
      )
    };
    let total = plan.samples.len();
    let Some(sample) = plan.samples.get(index).copied() else {
      return Err(GeoError::new(
        GeoErrorKind::InvalidOptions,
        format!("the route has {total} samples, so there is no sample {index} to move to"),
      ));
    };

    if control.state() == PlaybackState::Playing {
      control.position.seek(index);
      control.wake.notify_one();
      return self.status(device_id).ok_or_else(|| no_route(device_id));
    }

    // Not playing: the sample is sent from here, so the next to send is the
    // one after it.
    control.position.seek(index + 1);
    let _ = control.state.compare_exchange(
      PlaybackState::Finished.code(),
      PlaybackState::Idle.code(),
      Ordering::SeqCst,
      Ordering::SeqCst,
    );
    let generation = control.generation.load(Ordering::SeqCst);
    fixes
      .send(fix_for(&sample, options.satellites), SEEK_DEADLINE)
      .await?;
    // A stop or a reload while the fix was in flight owns the route now.
    if control.generation.load(Ordering::SeqCst) == generation {
      emit(progress, device_id, route_id, &control, &plan, index, None);
    }
    self.status(device_id).ok_or_else(|| no_route(device_id))
  }

  /// Change the wall-clock multiplier of a route, playing or not.
  ///
  /// The plan is not rebuilt, because the plan is in route time and the
  /// multiplier is not part of it. A playing route sends its next sample one
  /// new tick after the last one.
  pub fn set_speed(&self, device_id: &str, multiplier: f64) -> Result<RouteStatus, GeoError> {
    if !multiplier.is_finite()
      || !(MIN_SPEED_MULTIPLIER..=MAX_SPEED_MULTIPLIER).contains(&multiplier)
    {
      return Err(GeoError::new(
        GeoErrorKind::InvalidOptions,
        format!(
          "the playback speed must be between {MIN_SPEED_MULTIPLIER}x and {MAX_SPEED_MULTIPLIER}x; {multiplier}x was asked for"
        ),
      ));
    }
    let control = self.control_for(device_id)?;
    control
      .speed_milli
      .store(milli(multiplier), Ordering::SeqCst);
    // Wake a waiting task so a speed-up is felt at once rather than after the
    // old, longer interval has run out.
    control.wake.notify_one();
    self.status(device_id).ok_or_else(|| no_route(device_id))
  }

  /// Turn looping on or off, playing or not.
  pub fn set_looping(&self, device_id: &str, looping: bool) -> Result<RouteStatus, GeoError> {
    let control = self.control_for(device_id)?;
    control.looping.store(looping, Ordering::SeqCst);
    self.status(device_id).ok_or_else(|| no_route(device_id))
  }

  /// Drop a device's route and stop its task.
  /// Returns whether a route was actually loaded, so a caller tearing a device
  /// down can say what it stopped instead of guessing.
  pub fn forget(&self, device_id: &str) -> bool {
    let mut registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
    match registry.remove(device_id) {
      Some(entry) => {
        entry.control.cancel();
        true
      }
      None => false,
    }
  }

  /// Cancel and forget every route. For the exit path, where the authority on
  /// what is playing is this registry rather than the device catalog: a route
  /// whose device record was already cleared is exactly the one a loop over
  /// devices would miss.
  pub fn forget_all(&self) -> usize {
    let mut registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
    let count = registry.len();
    for (_, entry) in registry.drain() {
      entry.control.cancel();
    }
    count
  }

  fn control_for(&self, device_id: &str) -> Result<Arc<Control>, GeoError> {
    let registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
    registry
      .get(device_id)
      .map(|entry| Arc::clone(&entry.control))
      .ok_or_else(|| no_route(device_id))
  }
}

fn no_route(device_id: &str) -> GeoError {
  GeoError::new(
    GeoErrorKind::NoRouteLoaded,
    format!("no route is loaded for {device_id}; open a GPX, KML or KMZ file first"),
  )
}

/// Everything one playback task needs. A struct because eight loose arguments
/// is where a parameter list stops being readable.
struct RunArgs {
  device_id: String,
  route_id: u64,
  plan: Arc<Plan>,
  options: PlaybackOptions,
  control: Arc<Control>,
  generation: u64,
  fixes: Arc<dyn FixSink>,
  progress: Arc<dyn ProgressSink>,
}

/// The playback loop.
///
/// Sample N is due at a fixed time from the anchor (see [`Schedule`]), so the
/// time a send takes does not add up. A send that makes the loop late skips
/// to the sample that is due now. A resume or a seek makes a new anchor at
/// once; a new speed makes one a new tick after the last fix.
///
/// Exits when its generation is retired, when the state leaves `Playing`/
/// `Paused`, or when the route ends without looping.
async fn run(args: RunArgs) {
  let RunArgs {
    device_id,
    route_id,
    plan,
    options,
    control,
    generation,
    fixes,
    progress,
  } = args;
  let progress = progress.as_ref();
  let total = plan.samples.len();
  let mut failures = 0u32;
  // The schedule, with the seek count it was made for.
  let mut anchor: Option<(Schedule, u32)> = None;
  // When the last fix went out, so a new speed counts its first tick from it.
  let mut last_sent: Option<Instant> = None;

  loop {
    if control.generation.load(Ordering::SeqCst) != generation {
      return;
    }
    match control.state() {
      PlaybackState::Paused => {
        anchor = None;
        control.wake.notified().await;
        continue;
      }
      PlaybackState::Playing => {}
      // Idle (a stop) or Finished: this task is done.
      PlaybackState::Idle | PlaybackState::Finished => return,
    }

    let now = Instant::now();
    let cursor = control.position.load();
    let tick = control.tick();
    let schedule = match anchor {
      Some((schedule, seeks)) if seeks == cursor.seeks && schedule.tick() == tick => schedule,
      // A new speed. Never in the past, so a speed-up does not skip samples.
      Some((_, seeks)) if seeks == cursor.seeks => Schedule::new(
        last_sent.map_or(now, |sent| (sent + tick).max(now)),
        cursor.index,
        tick,
      ),
      // The first sample, a resume or a seek: the cursor is due now.
      _ => Schedule::new(now, cursor.index, tick),
    };
    anchor = Some((schedule, cursor.seeks));

    if cursor.index >= total {
      if !control.looping.load(Ordering::SeqCst) {
        control.set_state(PlaybackState::Finished);
        emit(
          progress,
          &device_id,
          route_id,
          &control,
          &plan,
          total.saturating_sub(1),
          None,
        );
        return;
      }
      // The end of a lap. The next lap starts one tick after the last sample
      // of this one. Until then the cursor stays at the end, so the status
      // shows the sample the device is on.
      let next_lap = schedule.next_lap(now, total);
      let starts = next_lap.due(0);
      if starts > now {
        wait(&control, starts).await;
      } else if control.position.advance(cursor, 0) {
        control.lap.fetch_add(1, Ordering::SeqCst);
        anchor = Some((next_lap, cursor.seeks));
      }
      continue;
    }

    let index = match schedule.next(now, cursor.index, total) {
      Step::Send(index) => index,
      Step::Wait(until) => {
        wait(&control, until).await;
        continue;
      }
    };

    last_sent = Some(now);
    let result = fixes
      .send(
        fix_for(&plan.samples[index], options.satellites),
        send_deadline(tick),
      )
      .await;

    // A stop or a reload while the fix was in flight retires this task.
    if control.generation.load(Ordering::SeqCst) != generation {
      return;
    }
    let error = match result {
      Ok(()) => {
        failures = 0;
        None
      }
      Err(error) => {
        failures += 1;
        Some(error.message)
      }
    };
    // A seek while the fix was in flight wins: go on from where it put the
    // route.
    if !control.position.advance(cursor, index + 1) {
      continue;
    }
    // Give up *before* emitting, so the one event the UI sees for this tick
    // carries both the console's own words and the state they put playback in.
    // Two events — a failure and then a bare "finished" — would let a UI show
    // the second and lose the reason.
    let giving_up = failures >= MAX_CONSECUTIVE_FAILURES;
    if giving_up {
      log::warn!(
        "stopping route playback on {device_id} after {failures} consecutive failed fixes"
      );
      control.set_state(PlaybackState::Finished);
    }
    emit(
      progress, &device_id, route_id, &control, &plan, index, error,
    );
    if giving_up {
      return;
    }
  }
}

/// Sleep until `until`, or less when a pause, a stop, a seek or a new speed
/// wakes the task.
async fn wait(control: &Control, until: Instant) {
  tokio::select! {
    () = tokio::time::sleep_until(until) => {}
    () = control.wake.notified() => {}
  }
}

fn emit(
  progress: &dyn ProgressSink,
  device_id: &str,
  route_id: u64,
  control: &Control,
  plan: &Plan,
  index: usize,
  error: Option<String>,
) {
  let Some(sample) = plan.samples.get(index) else {
    return;
  };
  progress.emit(&RouteProgress {
    device_id: device_id.to_string(),
    route_id,
    state: control.state(),
    index,
    total: plan.samples.len(),
    elapsed_seconds: sample.offset_seconds,
    total_seconds: plan.total_seconds,
    latitude: sample.latitude,
    longitude: sample.longitude,
    altitude: sample.altitude,
    bearing_degrees: sample.bearing_degrees,
    speed_mps: sample.speed_mps,
    speed_knots: sample.speed_knots,
    lap: control.lap.load(Ordering::SeqCst),
    speed_multiplier: control.multiplier(),
    error,
  });
}

#[cfg(test)]
mod tests {
  use super::super::route::fixtures::{close, point, route_of};
  use super::*;
  use std::sync::atomic::AtomicUsize;

  #[test]
  fn the_multiplier_survives_the_round_trip_through_its_atomic() {
    for value in [0.1, 0.25, 1.0, 2.5, 10.0] {
      close(f64::from(milli(value)) / 1000.0, value, 1e-9);
    }
    assert_eq!(milli(f64::NAN), 1000);
    assert_eq!(milli(1000.0), 10_000);
  }

  #[test]
  fn playback_state_codes_round_trip() {
    for state in [
      PlaybackState::Idle,
      PlaybackState::Playing,
      PlaybackState::Paused,
      PlaybackState::Finished,
    ] {
      assert_eq!(PlaybackState::from_code(state.code()), state);
    }
    assert_eq!(PlaybackState::from_code(200), PlaybackState::Idle);
  }

  // -- the engine -----------------------------------------------------------

  /// Records every fix it is handed, when each send started and its
  /// deadline. A send can be made slow, and every send can be made to fail.
  struct Recorder {
    fixes: Mutex<Vec<Fix>>,
    starts: Mutex<Vec<Instant>>,
    deadlines: Mutex<Vec<Duration>>,
    /// How long a send takes, by call number from 0.
    delays: Mutex<HashMap<usize, Duration>>,
    /// How long any other send takes.
    every: Mutex<Duration>,
    fail: AtomicBool,
    calls: AtomicUsize,
  }

  impl Recorder {
    fn new() -> Arc<Self> {
      Arc::new(Self {
        fixes: Mutex::new(Vec::new()),
        starts: Mutex::new(Vec::new()),
        deadlines: Mutex::new(Vec::new()),
        delays: Mutex::new(HashMap::new()),
        every: Mutex::new(Duration::ZERO),
        fail: AtomicBool::new(false),
        calls: AtomicUsize::new(0),
      })
    }

    fn delay(&self, call: usize, delay: Duration) {
      self
        .delays
        .lock()
        .expect("recorder lock")
        .insert(call, delay);
    }

    fn delay_every(&self, delay: Duration) {
      *self.every.lock().expect("recorder lock") = delay;
    }

    fn sent(&self) -> Vec<Fix> {
      self.fixes.lock().expect("recorder lock").clone()
    }

    /// When each send started, in milliseconds after `start`.
    fn started_at(&self, start: Instant) -> Vec<u128> {
      self
        .starts
        .lock()
        .expect("recorder lock")
        .iter()
        .map(|at| at.duration_since(start).as_millis())
        .collect()
    }

    fn deadlines(&self) -> Vec<Duration> {
      self.deadlines.lock().expect("recorder lock").clone()
    }
  }

  impl FixSink for Recorder {
    fn send(
      &self,
      fix: Fix,
      deadline: Duration,
    ) -> Pin<Box<dyn Future<Output = Result<(), GeoError>> + Send + '_>> {
      let call = self.calls.fetch_add(1, Ordering::SeqCst);
      self
        .starts
        .lock()
        .expect("recorder lock")
        .push(Instant::now());
      self.deadlines.lock().expect("recorder lock").push(deadline);
      let delay = self
        .delays
        .lock()
        .expect("recorder lock")
        .get(&call)
        .copied()
        .unwrap_or_else(|| *self.every.lock().expect("recorder lock"));
      let fail = self.fail.load(Ordering::SeqCst);
      if !fail {
        self.fixes.lock().expect("recorder lock").push(fix);
      }
      Box::pin(async move {
        if !delay.is_zero() {
          tokio::time::sleep(delay).await;
        }
        if fail {
          Err(GeoError::new(
            GeoErrorKind::Console,
            "KO: the console went away".to_string(),
          ))
        } else {
          Ok(())
        }
      })
    }
  }

  /// A [`ProgressSink`] that throws everything away, for the tests that only
  /// care what reached the device.
  struct NullProgress;

  impl ProgressSink for NullProgress {
    fn emit(&self, _progress: &RouteProgress) {}
  }

  #[derive(Default)]
  struct ProgressRecorder {
    events: Mutex<Vec<RouteProgress>>,
  }

  impl ProgressSink for ProgressRecorder {
    fn emit(&self, progress: &RouteProgress) {
      self
        .events
        .lock()
        .expect("progress lock")
        .push(progress.clone());
    }
  }

  /// Three samples exactly: a 20 m leg at 10 m/s.
  fn short_route() -> Route {
    route_of(vec![point(0.0, 0.0), point(0.000_179_86, 0.0)])
  }

  /// About 112 samples at 10 m/s, each further north than the one before.
  fn long_route() -> Route {
    route_of(vec![point(0.0, 0.0), point(0.01, 0.0)])
  }

  fn fast_options() -> PlaybackOptions {
    PlaybackOptions {
      speed_multiplier: 10.0,
      default_speed_mps: 10.0,
      ..PlaybackOptions::default()
    }
  }

  /// One sample a second.
  fn real_time() -> PlaybackOptions {
    PlaybackOptions {
      speed_multiplier: 1.0,
      ..fast_options()
    }
  }

  /// Which samples of `route` the fixes were, in order. The samples of a
  /// route that runs north all have different latitudes.
  fn indices(route: &Route, options: &PlaybackOptions, fixes: &[Fix]) -> Vec<usize> {
    let plan = plan(route, options).expect("plan");
    fixes
      .iter()
      .map(|fix| {
        plan
          .samples
          .iter()
          .position(|sample| sample.latitude == fix.latitude)
          .expect("every fix is a sample of the route")
      })
      .collect()
  }

  /// Let the playback task run. The tests run on paused time, so this takes
  /// no wall time and every timing is exact.
  async fn settle(millis: u64) {
    tokio::time::sleep(Duration::from_millis(millis)).await;
  }

  #[tokio::test(start_paused = true)]
  async fn playing_a_route_delivers_every_sample_in_order_and_then_finishes() {
    let players = Players::default();
    players
      .load("dev-1", short_route(), fast_options())
      .expect("load");
    let recorder = Recorder::new();
    let progress = Arc::new(ProgressRecorder::default());
    players
      .play("dev-1", recorder.clone(), progress.clone())
      .expect("play");

    settle(700).await;

    let status = players.status("dev-1").expect("status");
    assert_eq!(status.state, PlaybackState::Finished);
    let sent = recorder.sent();
    assert_eq!(
      sent.len(),
      status.total,
      "every sample should have gone out"
    );
    assert!(
      sent.len() >= 3,
      "the short route should be at least 3 fixes"
    );
    // Monotonic northward progress, and the last fix is the destination.
    for pair in sent.windows(2) {
      assert!(pair[1].latitude >= pair[0].latitude, "{pair:?}");
    }
    close(sent.last().expect("sent").latitude, 0.000_179_86, 1e-9);
    // Every fix carries the satellite count and a speed, so the console gets a
    // complete positional argument list.
    assert_eq!(sent[0].satellites, Some(9));
    assert!(sent[0].speed_knots.is_some());

    let events = progress.events.lock().expect("progress lock").clone();
    assert_eq!(
      events.last().expect("events").state,
      PlaybackState::Finished
    );
    assert!(events.iter().all(|event| event.device_id == "dev-1"));
    assert!(events.iter().all(|event| event.error.is_none()));
  }

  #[tokio::test(start_paused = true)]
  async fn pause_holds_the_cursor_and_play_resumes_from_it() {
    let players = Players::default();
    let long = route_of(vec![point(0.0, 0.0), point(0.01, 0.0)]);
    players.load("dev-1", long, fast_options()).expect("load");
    let recorder = Recorder::new();
    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play");

    settle(250).await;
    let paused = players.pause("dev-1").expect("pause");
    assert_eq!(paused.state, PlaybackState::Paused);
    settle(250).await;
    let still = players.status("dev-1").expect("status");
    assert_eq!(
      still.index, paused.index,
      "a paused route must not keep sending"
    );

    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("resume");
    settle(250).await;
    let resumed = players.status("dev-1").expect("status");
    assert_eq!(resumed.state, PlaybackState::Playing);
    assert!(
      resumed.index > paused.index,
      "resuming should carry on: {} then {}",
      paused.index,
      resumed.index
    );
    players.stop("dev-1").expect("stop");
  }

  #[tokio::test(start_paused = true)]
  async fn stop_rewinds_to_the_start_and_stops_sending() {
    let players = Players::default();
    let long = route_of(vec![point(0.0, 0.0), point(0.01, 0.0)]);
    players.load("dev-1", long, fast_options()).expect("load");
    let recorder = Recorder::new();
    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play");

    settle(250).await;
    let stopped = players.stop("dev-1").expect("stop");
    assert_eq!(stopped.state, PlaybackState::Idle);
    assert_eq!(stopped.index, 0);
    let after_stop = recorder.calls.load(Ordering::SeqCst);
    settle(250).await;
    assert_eq!(
      recorder.calls.load(Ordering::SeqCst),
      after_stop,
      "a stopped route must send nothing more"
    );
    // And the route is still loaded, ready to play again.
    assert!(players.status("dev-1").is_some());
  }

  #[tokio::test(start_paused = true)]
  async fn a_looping_route_starts_again_and_counts_the_lap() {
    let players = Players::default();
    let options = PlaybackOptions {
      looping: true,
      ..fast_options()
    };
    players.load("dev-1", short_route(), options).expect("load");
    let recorder = Recorder::new();
    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play");

    settle(900).await;
    let status = players.status("dev-1").expect("status");
    assert_eq!(
      status.state,
      PlaybackState::Playing,
      "looping never finishes"
    );
    assert!(status.lap >= 1, "the route should have wrapped: {status:?}");
    assert!(recorder.sent().len() > status.total);
    players.stop("dev-1").expect("stop");
  }

  #[tokio::test(start_paused = true)]
  async fn playing_twice_does_not_start_a_second_task() {
    let players = Players::default();
    let long = route_of(vec![point(0.0, 0.0), point(0.01, 0.0)]);
    players.load("dev-1", long, fast_options()).expect("load");
    let recorder = Recorder::new();
    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play");
    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play again");

    settle(400).await;
    // Park it before counting. Reading the recorder and the cursor while a task
    // is live can catch the instant between the two, and the point of this test
    // is the ratio, not a race.
    players.pause("dev-1").expect("pause");
    settle(200).await;

    let status = players.status("dev-1").expect("status");
    let sent = recorder.sent();
    assert!(sent.len() > 1, "it should have got going: {}", sent.len());
    // Two tasks would each read the same cursor and each send, so the sends
    // would run at roughly twice the cursor. One send per cursor step is the
    // signature of exactly one task.
    assert_eq!(
      sent.len(),
      status.index,
      "one send per cursor step means exactly one task"
    );
    players.stop("dev-1").expect("stop");
  }

  #[tokio::test(start_paused = true)]
  async fn a_console_that_keeps_refusing_stops_playback_rather_than_hammering_it() {
    let players = Players::default();
    let long = route_of(vec![point(0.0, 0.0), point(0.01, 0.0)]);
    players.load("dev-1", long, fast_options()).expect("load");
    let recorder = Recorder::new();
    recorder.fail.store(true, Ordering::SeqCst);
    let progress = Arc::new(ProgressRecorder::default());
    players
      .play("dev-1", recorder.clone(), progress.clone())
      .expect("play");

    settle(900).await;
    let status = players.status("dev-1").expect("status");
    assert_eq!(status.state, PlaybackState::Finished);
    assert_eq!(
      recorder.calls.load(Ordering::SeqCst),
      MAX_CONSECUTIVE_FAILURES as usize,
      "it should give up after the fifth failure, not keep trying"
    );
    let events = progress.events.lock().expect("progress lock").clone();
    let last = events.last().expect("events").clone();
    assert_eq!(last.state, PlaybackState::Finished);
    let message = last.error.expect("the failure should be reported");
    assert!(message.contains("console went away"), "{message}");
  }

  #[tokio::test(start_paused = true)]
  async fn the_speed_can_be_changed_while_a_route_is_playing() {
    let players = Players::default();
    let long = route_of(vec![point(0.0, 0.0), point(0.01, 0.0)]);
    players.load("dev-1", long, fast_options()).expect("load");
    let recorder = Recorder::new();
    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play");
    let status = players.set_speed("dev-1", 0.5).expect("set speed");
    close(status.speed_multiplier, 0.5, 1e-9);
    settle(150).await;
    let slow = players.status("dev-1").expect("status");
    close(slow.speed_multiplier, 0.5, 1e-9);
    players.stop("dev-1").expect("stop");
  }

  #[tokio::test(start_paused = true)]
  async fn forgetting_a_device_stops_its_task() {
    let players = Players::default();
    let long = route_of(vec![point(0.0, 0.0), point(0.01, 0.0)]);
    players.load("dev-1", long, fast_options()).expect("load");
    let recorder = Recorder::new();
    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play");
    settle(200).await;
    players.forget("dev-1");
    let after = recorder.calls.load(Ordering::SeqCst);
    settle(300).await;
    assert_eq!(
      recorder.calls.load(Ordering::SeqCst),
      after,
      "a forgotten device must not keep receiving fixes at a port it no longer owns"
    );
    assert!(players.status("dev-1").is_none());
  }

  #[tokio::test(start_paused = true)]
  async fn loading_a_new_route_cancels_the_one_playing() {
    let players = Players::default();
    let long = route_of(vec![point(0.0, 0.0), point(0.01, 0.0)]);
    players
      .load("dev-1", long.clone(), fast_options())
      .expect("load");
    let recorder = Recorder::new();
    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play");
    settle(200).await;
    players
      .load("dev-1", short_route(), fast_options())
      .expect("reload");
    let after = recorder.calls.load(Ordering::SeqCst);
    settle(300).await;
    // The replaced task is retired; only a fresh `play` would send again.
    assert_eq!(recorder.calls.load(Ordering::SeqCst), after);
    let status = players.status("dev-1").expect("status");
    assert_eq!(status.state, PlaybackState::Idle);
    assert_eq!(status.index, 0);
  }

  #[test]
  fn commands_against_a_device_with_no_route_say_so() {
    let players = Players::default();
    for error in [
      players.pause("dev-1").expect_err("pause"),
      players.stop("dev-1").expect_err("stop"),
      players.set_speed("dev-1", 1.0).expect_err("speed"),
      players.set_looping("dev-1", true).expect_err("looping"),
    ] {
      assert_eq!(error.kind, GeoErrorKind::NoRouteLoaded);
      assert!(error.message.contains("dev-1"), "{}", error.message);
      assert!(error.message.contains("GPX"), "{}", error.message);
    }
    assert!(players.status("dev-1").is_none());
  }

  #[test]
  fn a_status_serialises_with_the_shape_the_frontend_mirrors() {
    let players = Players::default();
    let status = players
      .load("dev-1", short_route(), PlaybackOptions::default())
      .expect("load");
    let json = serde_json::to_string(&status).expect("serialize");
    for key in [
      "\"deviceId\"",
      "\"state\":\"idle\"",
      "\"speedMultiplier\"",
      "\"totalSeconds\"",
      "\"sampleCount\"",
      "\"distanceMetres\"",
      "\"bearingDegrees\"",
    ] {
      assert!(json.contains(key), "missing {key} in {json}");
    }
  }

  /// Pins every field name the frontend mirrors in `src/types/geo.ts`. A rename
  /// on either side breaks this test rather than the feature.
  #[test]
  fn the_progress_event_carries_the_shape_the_frontend_mirrors() {
    let progress = RouteProgress {
      device_id: "dev-1".to_string(),
      route_id: 4,
      state: PlaybackState::Playing,
      index: 3,
      total: 10,
      elapsed_seconds: 3.0,
      total_seconds: 9.5,
      latitude: 51.5072,
      longitude: -0.1276,
      altitude: Some(12.0),
      bearing_degrees: 90.0,
      speed_mps: 10.0,
      speed_knots: 19.438,
      lap: 1,
      speed_multiplier: 2.0,
      error: None,
    };
    let json = serde_json::to_string(&progress).expect("serialize");
    for key in [
      "\"deviceId\":\"dev-1\"",
      "\"routeId\":4",
      "\"state\":\"playing\"",
      "\"index\":3",
      "\"total\":10",
      "\"elapsedSeconds\"",
      "\"totalSeconds\"",
      "\"latitude\"",
      "\"longitude\"",
      "\"altitude\":12.0",
      "\"bearingDegrees\":90.0",
      "\"speedMps\"",
      "\"speedKnots\"",
      "\"lap\":1",
      "\"speedMultiplier\":2.0",
      "\"error\":null",
    ] {
      assert!(json.contains(key), "missing {key} in {json}");
    }
  }

  #[test]
  fn a_route_summary_serialises_every_field_the_frontend_reads() {
    let players = Players::default();
    players
      .load("dev-1", short_route(), PlaybackOptions::default())
      .expect("load");
    let status = players.status("dev-1").expect("status");
    let json = serde_json::to_string(&status.route).expect("serialize");
    for key in [
      "\"id\":1",
      "\"name\"",
      "\"source\"",
      "\"format\":\"gpx\"",
      "\"pointCount\":2",
      "\"sampleCount\"",
      "\"distanceMetres\"",
      "\"durationSeconds\"",
      "\"bounds\"",
      "\"north\"",
      "\"south\"",
      "\"east\"",
      "\"west\"",
      "\"timed\":false",
      "\"first\"",
      "\"last\"",
      "\"warnings\":[]",
    ] {
      assert!(json.contains(key), "missing {key} in {json}");
    }
  }

  #[test]
  fn the_progress_event_name_is_the_one_the_frontend_listens_for() {
    assert_eq!(EVENT_ROUTE_PROGRESS, "geo-route-progress");
  }

  // -- the schedule (C8) ----------------------------------------------------

  /// Each send takes 300 ms. The samples still go out once a second: the
  /// time a send takes does not add up.
  #[tokio::test(start_paused = true)]
  async fn a_slow_console_does_not_push_the_next_samples_back() {
    let players = Players::default();
    players
      .load("dev-1", long_route(), real_time())
      .expect("load");
    let recorder = Recorder::new();
    recorder.delay_every(Duration::from_millis(300));
    let start = Instant::now();
    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play");

    settle(5_500).await;
    players.pause("dev-1").expect("pause");

    assert_eq!(
      recorder.started_at(start),
      vec![0, 1_000, 2_000, 3_000, 4_000, 5_000]
    );
    assert_eq!(
      indices(&long_route(), &real_time(), &recorder.sent()),
      vec![0, 1, 2, 3, 4, 5]
    );
  }

  /// The second send takes 3.5 s. Samples 2 and 3 were due while it was in
  /// flight, so they are skipped, and sample 4 goes out at once.
  #[tokio::test(start_paused = true)]
  async fn a_send_that_takes_several_ticks_skips_to_the_sample_due_now() {
    let players = Players::default();
    players
      .load("dev-1", long_route(), real_time())
      .expect("load");
    let recorder = Recorder::new();
    recorder.delay(1, Duration::from_millis(3_500));
    let start = Instant::now();
    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play");

    settle(5_500).await;
    players.pause("dev-1").expect("pause");

    assert_eq!(
      indices(&long_route(), &real_time(), &recorder.sent()),
      vec![0, 1, 4, 5]
    );
    assert_eq!(recorder.started_at(start), vec![0, 1_000, 4_500, 5_000]);
  }

  #[tokio::test(start_paused = true)]
  async fn each_fix_gets_a_deadline_of_about_one_tick() {
    let players = Players::default();
    let options = PlaybackOptions {
      speed_multiplier: 2.0,
      ..real_time()
    };
    players.load("dev-1", long_route(), options).expect("load");
    let recorder = Recorder::new();
    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play");
    settle(10).await;
    players.pause("dev-1").expect("pause");

    assert_eq!(recorder.deadlines(), vec![Duration::from_millis(500)]);
    assert_eq!(send_deadline(tick_for(1.0)), Duration::from_secs(1));
    // At 10x a tick is 100 ms; the deadline does not go below 250 ms.
    assert_eq!(send_deadline(tick_for(10.0)), MIN_SEND_DEADLINE);
  }

  /// At 200 ms the speed goes from 1x to 4x. The next sample is due one new
  /// tick (250 ms) after the last fix, and then every 250 ms.
  #[tokio::test(start_paused = true)]
  async fn a_speed_up_counts_the_new_tick_from_the_last_fix() {
    let players = Players::default();
    players
      .load("dev-1", long_route(), real_time())
      .expect("load");
    let recorder = Recorder::new();
    let start = Instant::now();
    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play");

    settle(200).await;
    players.set_speed("dev-1", 4.0).expect("speed");
    settle(900).await;
    players.pause("dev-1").expect("pause");

    assert_eq!(recorder.started_at(start), vec![0, 250, 500, 750, 1_000]);
    assert_eq!(
      indices(&long_route(), &real_time(), &recorder.sent()),
      vec![0, 1, 2, 3, 4],
      "a speed change does not skip samples"
    );
  }

  /// At 1.1 s the speed goes from 1x to 0.5x. The sample after the one sent
  /// at 1 s is due one new tick (2 s) after it.
  #[tokio::test(start_paused = true)]
  async fn a_slow_down_waits_one_new_tick_after_the_last_fix() {
    let players = Players::default();
    players
      .load("dev-1", long_route(), real_time())
      .expect("load");
    let recorder = Recorder::new();
    let start = Instant::now();
    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play");

    settle(1_100).await;
    players.set_speed("dev-1", 0.5).expect("speed");
    settle(4_000).await;
    players.pause("dev-1").expect("pause");

    assert_eq!(recorder.started_at(start), vec![0, 1_000, 3_000, 5_000]);
  }

  /// A looping route keeps its one-second rhythm across the end of a lap.
  #[tokio::test(start_paused = true)]
  async fn a_lap_restart_keeps_the_schedule() {
    let players = Players::default();
    let options = PlaybackOptions {
      looping: true,
      ..real_time()
    };
    let total = players
      .load("dev-1", short_route(), options)
      .expect("load")
      .total;
    let recorder = Recorder::new();
    let start = Instant::now();
    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play");

    let span = u64::try_from(total).expect("small") * 2 * 1_000;
    settle(span - 500).await;
    players.pause("dev-1").expect("pause");

    let expected: Vec<u128> = (0..2 * total as u128).map(|n| n * 1_000).collect();
    assert_eq!(recorder.started_at(start), expected);
    assert_eq!(players.status("dev-1").expect("status").lap, 1);
  }

  /// A stop while a slow fix is in flight sends nothing more, and the route
  /// stays at the start.
  #[tokio::test(start_paused = true)]
  async fn a_stop_during_a_slow_send_ends_the_task() {
    let players = Players::default();
    players
      .load("dev-1", long_route(), real_time())
      .expect("load");
    let recorder = Recorder::new();
    recorder.delay_every(Duration::from_millis(800));
    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play");

    settle(400).await;
    players.stop("dev-1").expect("stop");
    settle(5_000).await;

    assert_eq!(recorder.calls.load(Ordering::SeqCst), 1);
    let status = players.status("dev-1").expect("status");
    assert_eq!(status.state, PlaybackState::Idle);
    assert_eq!(status.index, 0);
  }

  // -- seek -----------------------------------------------------------------

  /// A playing route sends the sample it was moved to at once, then goes on
  /// one tick at a time from there.
  #[tokio::test(start_paused = true)]
  async fn seeking_a_playing_route_sends_that_sample_at_once() {
    let players = Players::default();
    players
      .load("dev-1", long_route(), real_time())
      .expect("load");
    let recorder = Recorder::new();
    let start = Instant::now();
    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play");

    settle(2_500).await;
    players
      .seek("dev-1", 40, recorder.as_ref(), &NullProgress)
      .await
      .expect("seek");
    settle(1_200).await;
    players.pause("dev-1").expect("pause");

    assert_eq!(
      indices(&long_route(), &real_time(), &recorder.sent()),
      vec![0, 1, 2, 40, 41]
    );
    assert_eq!(
      recorder.started_at(start),
      vec![0, 1_000, 2_000, 2_500, 3_500]
    );
    assert_eq!(players.status("dev-1").expect("status").index, 42);
  }

  /// A paused route sends the new sample once, says so on the progress event,
  /// and resumes after it.
  #[tokio::test(start_paused = true)]
  async fn seeking_a_paused_route_sends_the_sample_once_and_resumes_after_it() {
    let players = Players::default();
    players
      .load("dev-1", long_route(), real_time())
      .expect("load");
    let recorder = Recorder::new();
    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play");
    settle(1_500).await;
    players.pause("dev-1").expect("pause");

    let progress = ProgressRecorder::default();
    let status = players
      .seek("dev-1", 10, recorder.as_ref(), &progress)
      .await
      .expect("seek");
    assert_eq!(status.state, PlaybackState::Paused);
    assert_eq!(status.index, 11, "sample 10 went out, 11 is next");
    let current = status.current.expect("current");
    let event = progress
      .events
      .lock()
      .expect("progress lock")
      .last()
      .cloned()
      .expect("the seek is reported");
    assert_eq!(event.index, 10);
    assert_eq!(event.state, PlaybackState::Paused);
    assert_eq!(event.route_id, status.route.id);
    close(event.latitude, current.latitude, 1e-12);

    settle(5_000).await;
    assert_eq!(recorder.calls.load(Ordering::SeqCst), 3, "still paused");

    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("resume");
    settle(10).await;
    players.pause("dev-1").expect("pause");
    assert_eq!(
      indices(&long_route(), &real_time(), &recorder.sent()),
      vec![0, 1, 10, 11]
    );
  }

  #[tokio::test(start_paused = true)]
  async fn seeking_an_idle_route_moves_it_and_play_starts_after_it() {
    let players = Players::default();
    players
      .load("dev-1", long_route(), real_time())
      .expect("load");
    let recorder = Recorder::new();
    let status = players
      .seek("dev-1", 5, recorder.as_ref(), &NullProgress)
      .await
      .expect("seek");
    assert_eq!(status.state, PlaybackState::Idle);
    assert_eq!(status.index, 6);

    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play");
    settle(10).await;
    players.pause("dev-1").expect("pause");
    assert_eq!(
      indices(&long_route(), &real_time(), &recorder.sent()),
      vec![5, 6]
    );
  }

  #[tokio::test(start_paused = true)]
  async fn seeking_a_finished_route_makes_it_ready_to_play_from_there() {
    let players = Players::default();
    players
      .load("dev-1", short_route(), fast_options())
      .expect("load");
    let recorder = Recorder::new();
    players
      .play("dev-1", recorder.clone(), Arc::new(NullProgress))
      .expect("play");
    settle(2_000).await;
    assert_eq!(
      players.status("dev-1").expect("status").state,
      PlaybackState::Finished
    );

    let status = players
      .seek("dev-1", 0, recorder.as_ref(), &NullProgress)
      .await
      .expect("seek");
    assert_eq!(status.state, PlaybackState::Idle);
    assert_eq!(status.index, 1);
  }

  #[tokio::test(start_paused = true)]
  async fn a_seek_past_the_end_is_refused_and_sends_nothing() {
    let players = Players::default();
    let total = players
      .load("dev-1", short_route(), fast_options())
      .expect("load")
      .total;
    let recorder = Recorder::new();
    let error = players
      .seek("dev-1", total, recorder.as_ref(), &NullProgress)
      .await
      .expect_err("past the end");
    assert_eq!(error.kind, GeoErrorKind::InvalidOptions);
    assert_eq!(recorder.calls.load(Ordering::SeqCst), 0);
    let error = players
      .seek("dev-2", 0, recorder.as_ref(), &NullProgress)
      .await
      .expect_err("no route");
    assert_eq!(error.kind, GeoErrorKind::NoRouteLoaded);
  }

  /// The cursor and the seek count travel in one word.
  #[test]
  fn a_cursor_survives_the_round_trip_through_its_word() {
    for cursor in [
      Cursor { index: 0, seeks: 0 },
      Cursor {
        index: 86_401,
        seeks: 3,
      },
      Cursor {
        index: 7,
        seeks: u32::MAX,
      },
    ] {
      assert_eq!(Cursor::unpack(cursor.pack()), cursor);
    }
    let position = Position::default();
    let before = position.load();
    position.seek(before.index);
    assert!(
      !position.advance(before, 1),
      "a seek to the same sample still wins over the task"
    );
  }

  // -- preview --------------------------------------------------------------

  #[test]
  fn each_load_has_a_new_id_and_a_preview_of_its_own() {
    let players = Players::default();
    assert!(players.preview("dev-1").is_none());
    let first = players
      .load("dev-1", long_route(), real_time())
      .expect("load")
      .route
      .id;
    let second = players
      .load("dev-1", short_route(), real_time())
      .expect("load")
      .route
      .id;
    assert_ne!(first, second);
    let preview = players.preview("dev-1").expect("preview");
    assert_eq!(preview.route_id, second);
    assert_eq!(preview.points.len(), 2);
  }
}
