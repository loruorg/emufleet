//! Playback: the steps of a macro on one device, on time.
//!
//! Each step has a fixed start in the loop, computed one time from the
//! delays and the speed ([`timeline`]). The engine sleeps until that start,
//! not for a delay, so time that a step takes on the device is not added to
//! the steps after it, and the error does not grow over a long run. Only
//! when a loop ends late does the next loop start from now, so a slow device
//! does not get a burst of steps to catch up.
//!
//! The engine knows nothing about devices. A [`Target`] does the actions,
//! so the timing is testable with a fake one and tokio's paused clock.

use super::model::{Action, PlayOptions, Repeat, Step};
use futures_util::future::BoxFuture;
use serde::Serialize;
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;

/// How often a long wait asks if the device is still there.
pub const ALIVE_EVERY: Duration = Duration::from_millis(500);
/// The shortest loop, so a macro of instant steps that repeats does not spin.
pub const MIN_LOOP: Duration = Duration::from_millis(10);

/// What does the actions on one device.
pub trait Target: Send + Sync {
  /// Do one action, with its time already set for the speed. Points are
  /// fractions of the screen as it is now.
  fn perform<'a>(&'a self, action: &'a Action) -> BoxFuture<'a, Result<(), String>>;
  /// `Err` with the reason when the device can no longer play: it stopped
  /// or went away.
  fn alive(&self) -> BoxFuture<'_, Result<(), String>>;
}

/// The start of each step from the start of its loop, and the loop's length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timeline {
  pub starts: Vec<Duration>,
  pub length: Duration,
}

/// Where each step starts at `speed`.
pub fn timeline(steps: &[Step], speed: f64) -> Timeline {
  let scaled = |ms: u64| Duration::from_secs_f64(ms as f64 / 1000.0 / speed);
  let mut at = Duration::ZERO;
  let mut starts = Vec::with_capacity(steps.len());
  for step in steps {
    at += scaled(step.delay_ms);
    starts.push(at);
    at += scaled(step.action.duration_ms());
  }
  Timeline { starts, length: at }
}

/// Where a device is in a macro.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
  /// From 0.
  pub loop_index: u32,
  /// From 0.
  pub step_index: usize,
}

/// How a playback ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
  /// Every loop ran.
  Done { loops: u32 },
  /// Stopped from outside.
  Stopped,
  /// A step failed, or the device went away.
  Failed { step_index: usize, message: String },
}

/// Play `steps` on `target` until the repeat ends, `stop` turns true, or a
/// step fails. `progress` hears each step as it starts.
pub async fn play<T: Target + ?Sized>(
  steps: &[Step],
  options: PlayOptions,
  target: &T,
  mut stop: watch::Receiver<bool>,
  mut progress: impl FnMut(Progress) + Send,
) -> End {
  if steps.is_empty() {
    return End::Done { loops: 0 };
  }
  let plan = timeline(steps, options.speed);
  let actions: Vec<Action> = steps
    .iter()
    .map(|step| step.action.at_speed(options.speed))
    .collect();
  let gap = Duration::from_millis(options.gap_ms);
  let period = (plan.length + gap).max(MIN_LOOP);
  let began = Instant::now();
  let until = match options.repeat {
    Repeat::For { ms } => Some(began + Duration::from_millis(ms)),
    _ => None,
  };

  let mut loop_start = began;
  let mut loop_index: u32 = 0;
  loop {
    for (step_index, action) in actions.iter().enumerate() {
      let at = loop_start + plan.starts[step_index];
      if until.is_some_and(|until| at >= until) {
        return End::Done { loops: loop_index };
      }
      match wait_until(at, target, &mut stop).await {
        Waited::Stopped => return End::Stopped,
        Waited::Gone(message) => {
          return End::Failed {
            step_index,
            message,
          };
        }
        Waited::Ready => {}
      }
      progress(Progress {
        loop_index,
        step_index,
      });
      if let Action::Wait { .. } = action {
        // A wait is time in the timeline, not work on the device.
        continue;
      }
      let done = tokio::select! {
        biased;
        _ = stopped(&mut stop) => return End::Stopped,
        done = target.perform(action) => done,
      };
      if let Err(message) = done {
        // A device that stopped under a step says so, not the tool's error.
        let message = target.alive().await.err().unwrap_or(message);
        return End::Failed {
          step_index,
          message,
        };
      }
    }
    loop_index += 1;
    match options.repeat {
      Repeat::Times { count } if loop_index >= count => {
        // Let the last step's own time run out, so "done" means done.
        let end = loop_start + plan.length;
        if let Waited::Stopped = wait_until(end, target, &mut stop).await {
          return End::Stopped;
        }
        return End::Done { loops: loop_index };
      }
      _ => {}
    }
    let next = loop_start + period;
    if until.is_some_and(|until| next >= until) {
      return End::Done { loops: loop_index };
    }
    loop_start = next.max(Instant::now());
  }
}

enum Waited {
  Ready,
  Stopped,
  Gone(String),
}

/// Sleep until `at`, and ask the device if it is still there every
/// [`ALIVE_EVERY`] of a long wait.
async fn wait_until<T: Target + ?Sized>(
  at: Instant,
  target: &T,
  stop: &mut watch::Receiver<bool>,
) -> Waited {
  loop {
    if *stop.borrow() {
      return Waited::Stopped;
    }
    let now = Instant::now();
    if now >= at {
      return Waited::Ready;
    }
    let wake = at.min(now + ALIVE_EVERY);
    tokio::select! {
      biased;
      _ = stopped(stop) => return Waited::Stopped,
      () = tokio::time::sleep_until(wake) => {}
    }
    if wake < at
      && let Err(message) = target.alive().await
    {
      return Waited::Gone(message);
    }
  }
}

/// Resolves when the stop flag is true, or its sender is gone.
async fn stopped(stop: &mut watch::Receiver<bool>) {
  if stop.wait_for(|stop| *stop).await.is_err() {
    std::future::pending::<()>().await;
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::commands::TilePoint;
  use crate::stream::Geometry;
  use crate::stream::input::{DevicePoint, Fit, Tile, map_tile_point, normalize};
  use std::sync::Mutex;
  use std::sync::atomic::{AtomicBool, Ordering};

  /// Keeps each action with the time it started, from the test's start.
  struct Fake {
    began: Instant,
    seen: Mutex<Vec<(u64, Action)>>,
    /// Each action takes this long on the "device".
    cost: Duration,
    gone: AtomicBool,
    fail_on: Option<usize>,
  }

  impl Fake {
    fn new(cost_ms: u64) -> Self {
      Self {
        began: Instant::now(),
        seen: Mutex::new(Vec::new()),
        cost: Duration::from_millis(cost_ms),
        gone: AtomicBool::new(false),
        fail_on: None,
      }
    }

    fn times(&self) -> Vec<u64> {
      self.seen.lock().unwrap().iter().map(|(t, _)| *t).collect()
    }
  }

  impl Target for Fake {
    fn perform<'a>(&'a self, action: &'a Action) -> BoxFuture<'a, Result<(), String>> {
      Box::pin(async move {
        let index = {
          let mut seen = self.seen.lock().unwrap();
          seen.push((self.began.elapsed().as_millis() as u64, action.clone()));
          seen.len() - 1
        };
        tokio::time::sleep(self.cost).await;
        if self.fail_on == Some(index) {
          return Err("boom".into());
        }
        Ok(())
      })
    }

    fn alive(&self) -> BoxFuture<'_, Result<(), String>> {
      Box::pin(async move {
        if self.gone.load(Ordering::SeqCst) {
          Err("Pixel is not running.".into())
        } else {
          Ok(())
        }
      })
    }
  }

  fn tap(delay_ms: u64) -> Step {
    Step {
      delay_ms,
      action: Action::Tap { x: 0.5, y: 0.5 },
    }
  }

  fn options(speed: f64, repeat: Repeat, gap_ms: u64) -> PlayOptions {
    PlayOptions {
      speed,
      repeat,
      gap_ms,
    }
  }

  fn never_stop() -> (watch::Sender<bool>, watch::Receiver<bool>) {
    watch::channel(false)
  }

  #[test]
  fn the_timeline_adds_delays_and_durations() {
    let steps = vec![
      tap(100),
      Step {
        delay_ms: 50,
        action: Action::Swipe {
          x: 0.5,
          y: 0.9,
          to_x: 0.5,
          to_y: 0.1,
          duration_ms: 300,
        },
      },
      tap(200),
    ];
    let plan = timeline(&steps, 1.0);
    let ms: Vec<u128> = plan.starts.iter().map(Duration::as_millis).collect();
    assert_eq!(ms, [100, 150, 650]);
    assert_eq!(plan.length.as_millis(), 650);
    let fast = timeline(&steps, 2.0);
    let ms: Vec<u128> = fast.starts.iter().map(Duration::as_millis).collect();
    assert_eq!(ms, [50, 75, 325]);
    let slow = timeline(&steps, 0.25);
    assert_eq!(slow.length.as_millis(), 2600);
  }

  #[tokio::test(start_paused = true)]
  async fn steps_start_on_time_at_each_speed() {
    for (speed, expected) in [
      (1.0, [100, 300, 600]),
      (2.0, [50, 150, 300]),
      (0.5, [200, 600, 1200]),
    ] {
      let fake = Fake::new(0);
      let (_keep, stop) = never_stop();
      let end = play(
        &[tap(100), tap(200), tap(300)],
        options(speed, Repeat::Times { count: 1 }, 0),
        &fake,
        stop,
        |_| {},
      )
      .await;
      assert_eq!(end, End::Done { loops: 1 });
      assert_eq!(fake.times(), expected, "speed {speed}");
    }
  }

  #[tokio::test(start_paused = true)]
  async fn slow_steps_do_not_push_the_next_ones_late() {
    // Each tap takes 40 ms on the device; the steps are 100 ms apart.
    let fake = Fake::new(40);
    let (_keep, stop) = never_stop();
    let steps: Vec<Step> = (0..20).map(|_| tap(100)).collect();
    play(
      &steps,
      options(1.0, Repeat::Times { count: 1 }, 0),
      &fake,
      stop,
      |_| {},
    )
    .await;
    let expected: Vec<u64> = (1..=20).map(|i| i * 100).collect();
    assert_eq!(fake.times(), expected, "no drift over 20 steps");
  }

  #[tokio::test(start_paused = true)]
  async fn loops_repeat_with_a_gap_and_report_progress() {
    let fake = Fake::new(0);
    let (_keep, stop) = never_stop();
    let mut heard = Vec::new();
    let end = play(
      &[tap(100), tap(100)],
      options(1.0, Repeat::Times { count: 3 }, 50),
      &fake,
      stop,
      |p| heard.push((p.loop_index, p.step_index)),
    )
    .await;
    assert_eq!(end, End::Done { loops: 3 });
    assert_eq!(fake.times(), [100, 200, 350, 450, 600, 700]);
    assert_eq!(heard, [(0, 0), (0, 1), (1, 0), (1, 1), (2, 0), (2, 1)]);
  }

  #[tokio::test(start_paused = true)]
  async fn a_duration_stops_starting_steps_at_its_end() {
    let fake = Fake::new(0);
    let (_keep, stop) = never_stop();
    let end = play(
      &[tap(100)],
      options(1.0, Repeat::For { ms: 450 }, 0),
      &fake,
      stop,
      |_| {},
    )
    .await;
    assert_eq!(fake.times(), [100, 200, 300, 400]);
    assert_eq!(end, End::Done { loops: 4 });
  }

  #[tokio::test(start_paused = true)]
  async fn stop_ends_a_run_that_never_ends() {
    let fake = std::sync::Arc::new(Fake::new(0));
    let (tx, stop) = watch::channel(false);
    let player = {
      let fake = std::sync::Arc::clone(&fake);
      tokio::spawn(async move {
        play(
          &[tap(100)],
          options(1.0, Repeat::Forever, 0),
          &*fake,
          stop,
          |_| {},
        )
        .await
      })
    };
    tokio::time::sleep(Duration::from_millis(1050)).await;
    tx.send(true).expect("send");
    assert_eq!(player.await.expect("join"), End::Stopped);
    assert_eq!(fake.times().len(), 10);
  }

  #[tokio::test(start_paused = true)]
  async fn a_device_that_goes_away_during_a_wait_ends_the_run() {
    let fake = std::sync::Arc::new(Fake::new(0));
    let (_keep, stop) = never_stop();
    let steps = vec![
      tap(0),
      Step {
        delay_ms: 0,
        action: Action::Wait { ms: 60_000 },
      },
      tap(0),
    ];
    let player = {
      let fake = std::sync::Arc::clone(&fake);
      tokio::spawn(async move { play(&steps, PlayOptions::default(), &*fake, stop, |_| {}).await })
    };
    tokio::time::sleep(Duration::from_millis(2000)).await;
    fake.gone.store(true, Ordering::SeqCst);
    let end = player.await.expect("join");
    assert_eq!(
      end,
      End::Failed {
        step_index: 2,
        message: "Pixel is not running.".into()
      }
    );
    assert_eq!(fake.times(), [0], "the wait is not sent to the device");
  }

  #[tokio::test(start_paused = true)]
  async fn a_failed_step_ends_the_run_with_its_message() {
    let mut fake = Fake::new(0);
    fake.fail_on = Some(1);
    let (_keep, stop) = never_stop();
    let end = play(
      &[tap(10), tap(10), tap(10)],
      PlayOptions::default(),
      &fake,
      stop,
      |_| {},
    )
    .await;
    assert_eq!(
      end,
      End::Failed {
        step_index: 1,
        message: "boom".into()
      }
    );
  }

  #[tokio::test(start_paused = true)]
  async fn a_step_that_fails_because_the_device_stopped_says_so() {
    let mut fake = Fake::new(0);
    fake.fail_on = Some(0);
    fake.gone.store(true, Ordering::SeqCst);
    let (_keep, stop) = never_stop();
    let end = play(&[tap(0)], PlayOptions::default(), &fake, stop, |_| {}).await;
    assert_eq!(
      end,
      End::Failed {
        step_index: 0,
        message: "Pixel is not running.".into()
      }
    );
  }

  #[tokio::test(start_paused = true)]
  async fn speed_scales_gesture_time_on_the_device() {
    let fake = Fake::new(0);
    let (_keep, stop) = never_stop();
    let swipe = Step {
      delay_ms: 0,
      action: Action::Swipe {
        x: 0.5,
        y: 0.9,
        to_x: 0.5,
        to_y: 0.1,
        duration_ms: 400,
      },
    };
    play(
      &[swipe],
      options(4.0, Repeat::Times { count: 1 }, 0),
      &fake,
      stop,
      |_| {},
    )
    .await;
    assert_eq!(fake.seen.lock().unwrap()[0].1.duration_ms(), 100);
  }

  /// The real target sends each fraction as a point in a 1 by 1 tile that
  /// the screen fills ([`super::super::device`]). A point recorded on one
  /// screen lands on the same place of any other size or rotation.
  #[test]
  fn a_recorded_point_lands_on_the_same_place_of_any_screen() {
    let fill = |fraction: (f64, f64), screen: Geometry| -> DevicePoint {
      let point = TilePoint {
        tile: Tile {
          width: 1.0,
          height: 1.0,
        },
        x: fraction.0,
        y: fraction.1,
        fit: Fit::Fill,
      };
      map_tile_point(point.tile, screen, point.fit, point.x, point.y)
        .expect("map")
        .point
    };
    let phone = Geometry::new(1080, 2400);
    let recorded = normalize(DevicePoint::new(270, 1800), phone);

    assert_eq!(fill(recorded, phone), DevicePoint::new(270, 1800));
    assert_eq!(
      fill(recorded, Geometry::new(720, 1600)),
      DevicePoint::new(180, 1200)
    );
    // The same phone turned to landscape: the point keeps its place on the
    // screen as it is drawn now.
    assert_eq!(
      fill(recorded, Geometry::new(2400, 1080)),
      DevicePoint::new(601, 810)
    );
    assert_eq!(
      fill(recorded, Geometry::new(1600, 2560)),
      DevicePoint::new(400, 1920)
    );
  }
}
