//! When each sample of a playing route is due.
//!
//! Sample N is due at `anchor + (N - anchor index) * tick`. The time a send
//! takes does not move the next due time, so delays do not add up. When
//! playback falls behind, the engine skips to the sample that is due now. It
//! does not send the late samples one by one.
//!
//! Pure: the clock is an argument, so the tests do not wait.

use std::time::Duration;
use tokio::time::Instant;

/// The anchor of a playing route: sample `index` was due at `at`, and each
/// later sample is due one `tick` after the sample before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
  at: Instant,
  index: usize,
  tick: Duration,
}

/// What the engine does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
  /// Nothing is due yet. Look again at this instant.
  Wait(Instant),
  /// Send this sample now.
  Send(usize),
}

impl Schedule {
  /// Sample `index` is due at `at`.
  pub fn new(at: Instant, index: usize, tick: Duration) -> Self {
    Self {
      at,
      index,
      // A zero tick would make every sample due at once.
      tick: tick.max(Duration::from_millis(1)),
    }
  }

  pub fn tick(&self) -> Duration {
    self.tick
  }

  /// When sample `index` is due. A sample before the anchor is due at the
  /// anchor.
  pub fn due(&self, index: usize) -> Instant {
    let steps = u32::try_from(index.saturating_sub(self.index)).unwrap_or(u32::MAX);
    self.at + self.tick.saturating_mul(steps)
  }

  /// The sample that is due at `now`: the anchor sample plus one for each
  /// full tick since the anchor.
  pub fn due_index(&self, now: Instant) -> usize {
    let elapsed = now.saturating_duration_since(self.at).as_nanos();
    let ticks = elapsed / self.tick.as_nanos();
    self
      .index
      .saturating_add(usize::try_from(ticks).unwrap_or(usize::MAX))
  }

  /// What to do for a route with `total` samples whose next unsent sample is
  /// `cursor`. The caller handles `cursor >= total` (the end of a lap).
  ///
  /// A sample is never sent before it is due. When the due sample is past
  /// the cursor, the samples between are skipped. When the due sample is past
  /// the end, the last sample is sent, so the device always reaches the
  /// destination.
  pub fn next(&self, now: Instant, cursor: usize, total: usize) -> Step {
    let last = total.saturating_sub(1);
    let index = cursor.max(self.due_index(now)).min(last);
    let at = self.due(index);
    if at > now {
      Step::Wait(at)
    } else {
      Step::Send(index)
    }
  }

  /// The anchor of the next lap: its first sample is due one tick after the
  /// last sample of this lap. When that time is more than one lap ago (the
  /// host slept, for example), the new lap starts at `now`, so the engine
  /// does not run through all the lost laps.
  pub fn next_lap(&self, now: Instant, total: usize) -> Self {
    let start = self.due(total);
    let lap = self
      .tick
      .saturating_mul(u32::try_from(total).unwrap_or(u32::MAX));
    let at = if now.saturating_duration_since(start) > lap {
      now
    } else {
      start
    };
    Self {
      at,
      index: 0,
      tick: self.tick,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const TICK: Duration = Duration::from_secs(1);

  fn at(start: Instant, millis: u64) -> Instant {
    start + Duration::from_millis(millis)
  }

  #[test]
  fn each_sample_is_due_one_tick_after_the_one_before() {
    let start = Instant::now();
    let schedule = Schedule::new(start, 3, TICK);
    assert_eq!(schedule.due(3), start);
    assert_eq!(schedule.due(4), at(start, 1000));
    assert_eq!(schedule.due(10), at(start, 7000));
    // A sample before the anchor is not due in the past.
    assert_eq!(schedule.due(0), start);
  }

  #[test]
  fn the_sample_at_the_anchor_is_sent_at_once() {
    let start = Instant::now();
    let schedule = Schedule::new(start, 0, TICK);
    assert_eq!(schedule.next(start, 0, 10), Step::Send(0));
  }

  #[test]
  fn the_next_sample_waits_for_its_own_due_time() {
    let start = Instant::now();
    let schedule = Schedule::new(start, 0, TICK);
    // Sample 0 was sent at 300 ms; sample 1 is still due at 1 s, not 1.3 s.
    assert_eq!(
      schedule.next(at(start, 300), 1, 10),
      Step::Wait(at(start, 1000))
    );
    assert_eq!(schedule.next(at(start, 1000), 1, 10), Step::Send(1));
  }

  /// A send that took three and a half ticks skips the samples that went
  /// past while it was in flight.
  #[test]
  fn a_late_engine_skips_to_the_sample_due_now() {
    let start = Instant::now();
    let schedule = Schedule::new(start, 0, TICK);
    assert_eq!(schedule.next(at(start, 3500), 1, 10), Step::Send(3));
  }

  #[test]
  fn behind_past_the_end_sends_the_destination() {
    let start = Instant::now();
    let schedule = Schedule::new(start, 0, TICK);
    assert_eq!(schedule.next(at(start, 60_000), 2, 10), Step::Send(9));
  }

  #[test]
  fn a_fractional_tick_does_not_drift() {
    let start = Instant::now();
    let tick = Duration::from_secs_f64(1.0 / 3.0);
    let schedule = Schedule::new(start, 0, tick);
    for index in [1usize, 2, 3, 300, 86_399] {
      assert_eq!(schedule.due_index(schedule.due(index)), index);
    }
  }

  #[test]
  fn the_next_lap_starts_one_tick_after_the_last_sample() {
    let start = Instant::now();
    let schedule = Schedule::new(start, 0, TICK);
    // Three samples: due at 0, 1 and 2 s. The next lap starts at 3 s.
    let lap = schedule.next_lap(at(start, 2100), 3);
    assert_eq!(lap.due(0), at(start, 3000));
    assert_eq!(lap.due(1), at(start, 4000));
  }

  #[test]
  fn a_lap_lost_to_a_long_pause_starts_now() {
    let start = Instant::now();
    let schedule = Schedule::new(start, 0, TICK);
    let now = at(start, 3_600_000);
    let lap = schedule.next_lap(now, 3);
    assert_eq!(lap.due(0), now);
  }

  #[test]
  fn a_zero_tick_is_held_to_a_millisecond() {
    let start = Instant::now();
    let schedule = Schedule::new(start, 0, Duration::ZERO);
    assert_eq!(schedule.tick(), Duration::from_millis(1));
  }
}
