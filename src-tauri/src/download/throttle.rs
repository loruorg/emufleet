//! Progress on a timer: a fast download has more steps than a window can show.

use std::time::{Duration, Instant};

/// The shortest time between two steps.
const INTERVAL: Duration = Duration::from_millis(100);

/// Says when the next step is due.
#[derive(Debug, Default)]
pub struct Throttle {
  last: Option<Instant>,
}

impl Throttle {
  /// True when a step is due now. The first one always is.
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
  fn one_step_per_interval() {
    let mut throttle = Throttle::default();
    let start = Instant::now();
    assert!(throttle.due_at(start));
    assert!(!throttle.due_at(start + Duration::from_millis(30)));
    assert!(!throttle.due_at(start + Duration::from_millis(99)));
    assert!(throttle.due_at(start + INTERVAL));
    assert!(!throttle.due_at(start + INTERVAL + Duration::from_millis(1)));
  }
}
