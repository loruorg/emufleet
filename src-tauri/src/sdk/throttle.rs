//! Progress events on a timer.
//!
//! A download at 50 MB/s produced about 200 events a second when it reported
//! every 256 KB. The UI can show at most a few of them. One event per
//! [`INTERVAL`] is enough, and the last value always goes out.

use std::time::{Duration, Instant};

/// The shortest time between two progress events of one install.
pub const INTERVAL: Duration = Duration::from_millis(100);

/// Says when the next progress event is due.
#[derive(Debug, Default)]
pub struct Throttle {
  last: Option<Instant>,
}

impl Throttle {
  /// True when an event is due now. The first call is always due.
  pub fn due(&mut self) -> bool {
    self.due_at(Instant::now())
  }

  fn due_at(&mut self, now: Instant) -> bool {
    match self.last {
      Some(last) if now.duration_since(last) < INTERVAL => false,
      _ => {
        self.last = Some(now);
        true
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn one_event_per_interval() {
    let mut throttle = Throttle::default();
    let start = Instant::now();
    assert!(throttle.due_at(start));
    assert!(!throttle.due_at(start + Duration::from_millis(30)));
    assert!(!throttle.due_at(start + Duration::from_millis(99)));
    assert!(throttle.due_at(start + INTERVAL));
    assert!(!throttle.due_at(start + INTERVAL + Duration::from_millis(1)));
  }
}
