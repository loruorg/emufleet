//! Frames that the emulator pushes through its gRPC service.
//!
//! The adb loop in [`super::frames`] asks for a PNG on a timer, and each one
//! costs a process and a PNG encode in the guest: 0.2 to 1.3 s a frame here.
//! Here the emulator sends a frame each time the screen changes, as RGBA at
//! the display size of the stream, so the host decodes and scales nothing.
//!
//! - Rate: the emulator sends up to 60 frames a second. The stream sends at
//!   most the rate asked for, and always the newest frame: a frame inside the
//!   interval waits, and a newer one takes its place.
//! - A still screen sends nothing, so an unchanged frame goes out after
//!   [`KEEPALIVE`] to say that the stream is live.
//! - A screen that is off comes as an empty image, and goes out as one black
//!   pixel, as a `screencap` of a dark screen would.
//! - When the call fails or ends, it opens again after [`retry_delay`], for as
//!   long as the device is active.
//!
//! Each frame also says the emulator's rotation. The image is the touch panel
//! turned by that rotation, so the turn goes into the geometry cache and a
//! touch on the frame goes back to the panel with it.

use super::frames::{
  Feed, Frame, FrameProblem, FrameSink, Liveness, Pixels, StopReason, StreamState, StreamStopped,
  geometry_cache, retry_delay,
};
use super::rotation::Rotation;
use super::scale::Rgba;
use super::{Geometry, StreamError};
use crate::grpc::client::{Controller, rotation_of};
use crate::grpc::control::Image;
use crate::grpc::control::rotation::SkinRotation;
use futures_util::{Stream, StreamExt};
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The longest time with no message on the stream's channel. The webview
/// marks a picture stale after 4 s of silence.
pub const KEEPALIVE: Duration = Duration::from_secs(1);

/// One frame as the emulator sent it.
#[derive(Debug, Clone, PartialEq)]
pub struct Pushed {
  /// The device's screen size, turned as the image is.
  pub source: Geometry,
  /// The turn from the image to the touch panel.
  pub turn: Rotation,
  /// The image at the stream's size. `None` when the screen is off.
  pub pixels: Option<Rgba>,
  /// How old the frame was when it arrived.
  pub age: Duration,
}

/// The frames of one open call.
pub type PushFeed = Pin<Box<dyn Stream<Item = Result<Pushed, StreamError>> + Send>>;

/// The future a [`PushSource`] returns.
pub type OpenFuture<'a> = Pin<Box<dyn Future<Output = Result<PushFeed, StreamError>> + Send + 'a>>;

/// Something that opens a stream of pushed frames.
pub trait PushSource: Send + Sync + 'static {
  /// Open the stream, for frames no larger than `max`.
  fn open(&self, max: Option<Geometry>) -> OpenFuture<'_>;
}

/// Frames from `streamScreenshot`.
pub struct GrpcFrames {
  device_id: String,
  controller: Arc<Controller>,
}

impl GrpcFrames {
  pub fn new(device_id: String, controller: Arc<Controller>) -> Self {
    Self {
      device_id,
      controller,
    }
  }

  /// The feed with this source in it.
  pub fn feed(device_id: String, controller: Arc<Controller>) -> Feed {
    Feed::Push(Arc::new(Self::new(device_id, controller)))
  }
}

impl PushSource for GrpcFrames {
  fn open(&self, max: Option<Geometry>) -> OpenFuture<'_> {
    Box::pin(async move {
      let (width, height) = max.map_or((0, 0), |size| (size.width, size.height));
      let device_id = self.device_id.clone();
      let calls = self
        .controller
        .frames(width, height)
        .await
        .map_err(|error| StreamError::device(&device_id, "streamScreenshot", error.to_string()))?;
      let panel = self.controller.panel();
      let feed = calls.map(move |item| match item {
        Ok(image) => pushed(image, panel, now_us())
          .map_err(|detail| StreamError::device(&device_id, "streamScreenshot", detail)),
        Err(status) => Err(StreamError::device(
          &device_id,
          "streamScreenshot",
          status.message().to_string(),
        )),
      });
      Ok(Box::pin(feed) as PushFeed)
    })
  }
}

fn now_us() -> u64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |since| since.as_micros().try_into().unwrap_or(u64::MAX))
}

/// The turn that the emulator's rotation gives. Measured with a touch at
/// panel (300, 200): the frame showed it at (200, 780) in `LANDSCAPE` and at
/// (2200, 300) in `REVERSE_LANDSCAPE`, on a 2400x1080 frame.
pub fn turn_of(rotation: SkinRotation) -> Rotation {
  match rotation {
    SkinRotation::Portrait => Rotation::R0,
    SkinRotation::Landscape => Rotation::R90,
    SkinRotation::ReversePortrait => Rotation::R180,
    SkinRotation::ReverseLandscape => Rotation::R270,
  }
}

/// One gRPC image as a pushed frame. `panel` is the touch panel before any
/// turn, `now_us` the host clock. Pure.
pub fn pushed(image: Image, panel: (u32, u32), now_us: u64) -> Result<Pushed, String> {
  let turn = turn_of(rotation_of(&image));
  let source = match turn {
    Rotation::R0 | Rotation::R180 => Geometry::new(panel.0, panel.1),
    Rotation::R90 | Rotation::R270 => Geometry::new(panel.1, panel.0),
  };
  let age = match image.timestamp_us {
    0 => Duration::ZERO,
    stamp => Duration::from_micros(now_us.saturating_sub(stamp)),
  };
  let (width, height) = image
    .format
    .as_ref()
    .map_or((0, 0), |format| (format.width, format.height));
  if image.image.is_empty() {
    return Ok(Pushed {
      source,
      turn,
      pixels: None,
      age,
    });
  }
  let expected = u64::from(width) * u64::from(height) * 4;
  if expected == 0 || image.image.len() as u64 != expected {
    return Err(format!(
      "the emulator sent {} bytes for a {width}x{height} RGBA frame",
      image.image.len()
    ));
  }
  Ok(Pushed {
    source,
    turn,
    pixels: Some(Rgba {
      size: Geometry::new(width, height),
      pixels: image.image,
    }),
    age,
  })
}

/// The frames sent in the last second, for the rate a frame reports.
#[derive(Default)]
struct SendRate {
  sent: VecDeque<Instant>,
}

impl SendRate {
  fn record(&mut self, at: Instant) {
    self.sent.push_back(at);
  }

  fn per_second(&mut self, now: Instant) -> f64 {
    while self
      .sent
      .front()
      .is_some_and(|first| now.duration_since(*first) > Duration::from_secs(1))
    {
      self.sent.pop_front();
    }
    self.sent.len() as f64
  }
}

/// What one stream has learned so far.
#[derive(Default)]
struct Run {
  seq: u32,
  failures: u32,
  last_problem: Option<String>,
  rate: SendRate,
  /// The size of the last frame, for an unchanged one.
  source: Option<Geometry>,
}

impl Run {
  /// Send a frame, or an unchanged one when `frame` is `None`.
  fn send(&mut self, state: &StreamState, sink: &dyn FrameSink, frame: Option<(Pushed, Instant)>) {
    let now = Instant::now();
    let requested_fps = 1.0 / state.interval().as_secs_f64().max(0.001);
    let mut out = match frame {
      Some((pushed, arrived)) => {
        geometry_cache().put_turned(&state.device_id, pushed.source, pushed.turn);
        self.source = Some(pushed.source);
        state.frames.fetch_add(1, Ordering::Relaxed);
        self.rate.record(now);
        let pixels = pushed.pixels.unwrap_or_else(|| Rgba {
          size: Geometry::new(1, 1),
          pixels: vec![0, 0, 0, 255],
        });
        Frame {
          stream_id: state.stream_id,
          seq: 0,
          source: pushed.source,
          byte_len: pixels.pixels.len(),
          pixels: Pixels::Rgba(pixels),
          capture_ms: millis(pushed.age),
          wait_ms: millis(now.duration_since(arrived)),
          effective_fps: 0.0,
          requested_fps,
          backed_off: false,
        }
      }
      None => {
        let Some(source) = self.source else {
          return;
        };
        Frame {
          stream_id: state.stream_id,
          seq: 0,
          source,
          byte_len: 0,
          pixels: Pixels::Unchanged,
          capture_ms: 0,
          wait_ms: 0,
          effective_fps: 0.0,
          requested_fps,
          backed_off: false,
        }
      }
    };
    self.seq = self.seq.wrapping_add(1);
    out.seq = self.seq;
    out.effective_fps = self.rate.per_second(now).min(requested_fps);
    sink.frame(out);
  }

  /// Report a failure and wait before the next try. False when the device is
  /// no longer active and the stream must end.
  async fn failed(
    &mut self,
    state: &StreamState,
    sink: &dyn FrameSink,
    alive: &Liveness,
    message: String,
  ) -> bool {
    if !alive() {
      self.last_problem = Some(message);
      state.request_stop(StopReason::DeviceStopped);
      return false;
    }
    self.failures = self.failures.saturating_add(1);
    self.seq = self.seq.wrapping_add(1);
    let retry = retry_delay(self.failures);
    sink.problem(FrameProblem {
      device_id: state.device_id.clone(),
      stream_id: state.stream_id,
      seq: self.seq,
      message: message.clone(),
      consecutive_failures: self.failures,
      retry_in_ms: millis(retry),
    });
    self.last_problem = Some(message);
    tokio::select! {
      () = tokio::time::sleep(retry) => {}
      () = state.wake.notified() => {}
    }
    true
  }
}

fn millis(duration: Duration) -> u64 {
  duration.as_millis().try_into().unwrap_or(u64::MAX)
}

/// Drive one pushed stream until it is stopped or its device goes away.
pub(super) async fn run(
  state: Arc<StreamState>,
  source: Arc<dyn PushSource>,
  sink: Arc<dyn FrameSink>,
  alive: Liveness,
  keepalive: Duration,
) {
  let mut run = Run::default();

  'open: while state.stop_reason().is_none() {
    let opened = tokio::select! {
      opened = source.open(state.max) => opened,
      () = state.wake.notified() => continue 'open,
    };
    let mut feed = match opened {
      Ok(feed) => feed,
      Err(error) => {
        if run
          .failed(&state, sink.as_ref(), &alive, error.to_string())
          .await
        {
          continue 'open;
        }
        break 'open;
      }
    };

    let mut pending: Option<(Pushed, Instant)> = None;
    let mut last_sent: Option<Instant> = None;
    let mut last_out = Instant::now();
    while state.stop_reason().is_none() {
      let send_at = last_sent.map_or_else(Instant::now, |at| at + state.interval());
      let keepalive_at = last_out + keepalive;
      tokio::select! {
        item = feed.next() => match item {
          Some(Ok(frame)) => {
            run.failures = 0;
            run.last_problem = None;
            pending = Some((frame, Instant::now()));
          }
          ended => {
            let message = match ended {
              Some(Err(error)) => error.to_string(),
              _ => format!("The emulator ended the frame stream of {}.", state.device_id),
            };
            if run.failed(&state, sink.as_ref(), &alive, message).await {
              continue 'open;
            }
            break 'open;
          }
        },
        () = tokio::time::sleep_until(send_at.into()), if pending.is_some() => {
          run.send(&state, sink.as_ref(), pending.take());
          let now = Instant::now();
          last_sent = Some(now);
          last_out = now;
        }
        () = tokio::time::sleep_until(keepalive_at.into()), if pending.is_none() => {
          run.send(&state, sink.as_ref(), None);
          last_out = Instant::now();
        }
        () = state.wake.notified() => {}
      }
    }
  }

  let reason = state.stop_reason().unwrap_or(StopReason::Requested);
  sink.stopped(StreamStopped {
    device_id: state.device_id.clone(),
    stream_id: state.stream_id,
    frames: state.frames.load(Ordering::Relaxed),
    reason,
    detail: (reason == StopReason::DeviceStopped)
      .then_some(run.last_problem)
      .flatten(),
  });
  if reason != StopReason::Replaced {
    geometry_cache().forget(&state.device_id);
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::grpc::control::{ImageFormat, Rotation as GrpcRotation};
  use std::sync::Mutex;
  use tokio::sync::mpsc;

  fn image(width: u32, height: u32, tag: u8, rotation: SkinRotation, stamp: u64) -> Image {
    Image {
      format: Some(ImageFormat {
        width,
        height,
        rotation: Some(GrpcRotation {
          rotation: rotation.into(),
          ..GrpcRotation::default()
        }),
        ..ImageFormat::default()
      }),
      image: vec![tag; (width * height * 4) as usize],
      timestamp_us: stamp,
      ..Image::default()
    }
  }

  #[test]
  fn an_image_becomes_rgba_with_the_turned_device_size_and_its_age() {
    let frame = pushed(
      image(4, 2, 7, SkinRotation::Landscape, 1_000),
      (1080, 2400),
      4_000,
    )
    .expect("valid");
    assert_eq!(frame.source, Geometry::new(2400, 1080));
    assert_eq!(frame.turn, Rotation::R90);
    assert_eq!(frame.age, Duration::from_millis(3));
    let pixels = frame.pixels.expect("pixels");
    assert_eq!(pixels.size, Geometry::new(4, 2));
    assert_eq!(pixels.pixels.len(), 32);
  }

  #[test]
  fn an_empty_image_is_a_dark_screen_and_a_short_one_is_refused() {
    let mut dark = image(4, 2, 0, SkinRotation::Portrait, 0);
    dark.image.clear();
    let frame = pushed(dark, (1080, 2400), 9).expect("valid");
    assert_eq!(frame.pixels, None);
    assert_eq!(frame.source, Geometry::new(1080, 2400));
    assert_eq!(frame.age, Duration::ZERO);

    let mut short = image(4, 2, 0, SkinRotation::Portrait, 0);
    short.image.truncate(10);
    let error = pushed(short, (1080, 2400), 0).expect_err("refused");
    assert!(error.contains("4x2"), "{error}");
  }

  #[test]
  fn each_emulator_rotation_has_its_own_turn() {
    assert_eq!(turn_of(SkinRotation::Portrait), Rotation::R0);
    assert_eq!(turn_of(SkinRotation::Landscape), Rotation::R90);
    assert_eq!(turn_of(SkinRotation::ReversePortrait), Rotation::R180);
    assert_eq!(turn_of(SkinRotation::ReverseLandscape), Rotation::R270);
  }

  type Item = Result<Pushed, StreamError>;

  /// Each `open` takes the next scripted answer: a refusal, or a channel the
  /// test writes frames into.
  struct Scripted {
    opens: Mutex<Vec<Result<mpsc::UnboundedReceiver<Item>, StreamError>>>,
  }

  impl Scripted {
    fn new(mut opens: Vec<Result<mpsc::UnboundedReceiver<Item>, StreamError>>) -> Arc<Self> {
      opens.reverse();
      Arc::new(Self {
        opens: Mutex::new(opens),
      })
    }
  }

  impl PushSource for Scripted {
    fn open(&self, _max: Option<Geometry>) -> OpenFuture<'_> {
      let next = self.opens.lock().expect("lock").pop();
      Box::pin(async move {
        match next {
          Some(Ok(receiver)) => {
            let feed = futures_util::stream::unfold(receiver, |mut receiver| async move {
              receiver.recv().await.map(|item| (item, receiver))
            });
            Ok(Box::pin(feed) as PushFeed)
          }
          Some(Err(error)) => Err(error),
          None => std::future::pending().await,
        }
      })
    }
  }

  #[derive(Default)]
  struct Sink {
    frames: Mutex<Vec<Frame>>,
    problems: Mutex<Vec<FrameProblem>>,
    stopped: Mutex<Vec<StreamStopped>>,
  }

  impl FrameSink for Sink {
    fn frame(&self, frame: Frame) {
      self.frames.lock().expect("lock").push(frame);
    }
    fn problem(&self, event: FrameProblem) {
      self.problems.lock().expect("lock").push(event);
    }
    fn stopped(&self, event: StreamStopped) {
      self.stopped.lock().expect("lock").push(event);
    }
  }

  impl Sink {
    fn tags(&self) -> Vec<u8> {
      self
        .frames
        .lock()
        .expect("lock")
        .iter()
        .filter_map(|frame| match &frame.pixels {
          Pixels::Rgba(rgba) => rgba.pixels.first().copied(),
          _ => None,
        })
        .collect()
    }
    fn unchanged(&self) -> usize {
      self
        .frames
        .lock()
        .expect("lock")
        .iter()
        .filter(|frame| frame.pixels == Pixels::Unchanged)
        .count()
    }
  }

  fn frame(tag: u8) -> Item {
    Ok(Pushed {
      source: Geometry::new(2, 2),
      turn: Rotation::R0,
      pixels: Some(Rgba {
        size: Geometry::new(1, 1),
        pixels: vec![tag, 0, 0, 255],
      }),
      age: Duration::ZERO,
    })
  }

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

  fn start(
    device: &str,
    interval: Duration,
    source: Arc<Scripted>,
    alive: Liveness,
    keepalive: Duration,
  ) -> (Arc<StreamState>, Arc<Sink>, tokio::task::JoinHandle<()>) {
    let state = Arc::new(StreamState::new(device, interval, None));
    let sink = Arc::new(Sink::default());
    let task = tokio::spawn(run(
      Arc::clone(&state),
      source,
      sink.clone(),
      alive,
      keepalive,
    ));
    (state, sink, task)
  }

  #[tokio::test]
  async fn a_burst_sends_the_first_frame_then_only_the_newest() {
    let (tx, rx) = mpsc::unbounded_channel();
    let (state, sink, task) = start(
      "push-burst",
      Duration::from_millis(300),
      Scripted::new(vec![Ok(rx)]),
      Arc::new(|| true),
      Duration::from_secs(60),
    );
    tx.send(frame(1)).expect("send");
    assert!(wait_until(|| sink.tags() == vec![1]).await);
    for tag in 2..=5 {
      tx.send(frame(tag)).expect("send");
    }
    assert!(
      wait_until(|| sink.tags() == vec![1, 5]).await,
      "{:?}",
      sink.tags()
    );
    state.request_stop(StopReason::Requested);
    task.await.expect("joins");
    let stopped = sink.stopped.lock().expect("lock");
    assert_eq!(stopped[0].reason, StopReason::Requested);
    assert_eq!(stopped[0].frames, 2);
  }

  #[tokio::test]
  async fn a_still_screen_still_says_the_stream_is_live() {
    let (tx, rx) = mpsc::unbounded_channel();
    let (state, sink, task) = start(
      "push-still",
      Duration::from_millis(10),
      Scripted::new(vec![Ok(rx)]),
      Arc::new(|| true),
      Duration::from_millis(30),
    );
    tx.send(frame(1)).expect("send");
    assert!(wait_until(|| sink.unchanged() >= 2).await);
    let frames = sink.frames.lock().expect("lock").clone();
    assert!(frames.windows(2).all(|pair| pair[1].seq > pair[0].seq));
    assert!(
      frames
        .iter()
        .all(|frame| frame.source == Geometry::new(2, 2))
    );
    state.request_stop(StopReason::Requested);
    task.await.expect("joins");
  }

  #[tokio::test]
  async fn a_refused_open_is_reported_and_tried_again() {
    let (tx, rx) = mpsc::unbounded_channel();
    let (state, sink, task) = start(
      "push-retry",
      Duration::from_millis(10),
      Scripted::new(vec![
        Err(StreamError::device(
          "push-retry",
          "streamScreenshot",
          "refused",
        )),
        Ok(rx),
      ]),
      Arc::new(|| true),
      Duration::from_secs(60),
    );
    tx.send(frame(9)).expect("send");
    assert!(wait_until(|| sink.tags() == vec![9]).await);
    let problems = sink.problems.lock().expect("lock").clone();
    assert_eq!(problems.len(), 1);
    assert!(problems[0].message.contains("refused"));
    state.request_stop(StopReason::Requested);
    task.await.expect("joins");
  }

  #[tokio::test]
  async fn a_stream_that_ends_on_a_stopped_device_ends_the_stream() {
    let (tx, rx) = mpsc::unbounded_channel::<Item>();
    drop(tx);
    let (_state, sink, task) = start(
      "push-gone",
      Duration::from_millis(10),
      Scripted::new(vec![Ok(rx)]),
      Arc::new(|| false),
      Duration::from_secs(60),
    );
    task.await.expect("joins");
    let stopped = sink.stopped.lock().expect("lock");
    assert_eq!(stopped[0].reason, StopReason::DeviceStopped);
    assert!(
      stopped[0]
        .detail
        .as_deref()
        .is_some_and(|detail| detail.contains("ended")),
      "{:?}",
      stopped[0].detail
    );
  }
}
