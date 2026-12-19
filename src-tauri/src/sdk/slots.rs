//! The pool of install slots: how many packages download and unpack at once.
//!
//! The limit is the user's "Downloads at once" preference, so it changes while
//! installs run. A lower limit never stops a running install; the next install
//! waits until the running count is below the new limit.

use std::sync::{Mutex, OnceLock};
use tokio::sync::Notify;

/// The limit before the preference arrives, and the preference's default.
pub const DEFAULT_LIMIT: usize = 2;
/// The highest limit the preference offers.
pub const MAX_LIMIT: usize = 4;

#[derive(Debug)]
struct Counts {
  limit: usize,
  running: usize,
}

/// A pool with a limit that can change.
#[derive(Debug)]
pub struct Slots {
  counts: Mutex<Counts>,
  changed: Notify,
}

/// One held slot. Dropping it gives the slot back.
#[derive(Debug)]
pub struct Slot {
  pool: &'static Slots,
}

impl Drop for Slot {
  fn drop(&mut self) {
    self.pool.release();
  }
}

impl Slots {
  const fn new(limit: usize) -> Self {
    Self {
      counts: Mutex::new(Counts { limit, running: 0 }),
      changed: Notify::const_new(),
    }
  }

  fn counts(&self) -> std::sync::MutexGuard<'_, Counts> {
    self.counts.lock().unwrap_or_else(|e| e.into_inner())
  }

  /// A slot now, or `None` when the pool is full.
  pub fn try_acquire(&'static self) -> Option<Slot> {
    let mut counts = self.counts();
    if counts.running >= counts.limit {
      return None;
    }
    counts.running += 1;
    Some(Slot { pool: self })
  }

  /// Wait for a slot.
  pub async fn acquire(&'static self) -> Slot {
    loop {
      let notified = self.changed.notified();
      tokio::pin!(notified);
      // Register before the check, so a release between the check and the
      // wait still wakes this task.
      notified.as_mut().enable();
      if let Some(slot) = self.try_acquire() {
        return slot;
      }
      notified.await;
    }
  }

  /// Set the limit, clamped to `1..=MAX_LIMIT`. Returns the limit applied.
  pub fn set_limit(&self, limit: usize) -> usize {
    let limit = limit.clamp(1, MAX_LIMIT);
    self.counts().limit = limit;
    self.changed.notify_waiters();
    limit
  }

  pub fn limit(&self) -> usize {
    self.counts().limit
  }

  fn release(&self) {
    {
      let mut counts = self.counts();
      counts.running = counts.running.saturating_sub(1);
    }
    self.changed.notify_waiters();
  }
}

/// The process-wide pool every install draws on.
pub fn install_slots() -> &'static Slots {
  static SLOTS: OnceLock<Slots> = OnceLock::new();
  SLOTS.get_or_init(|| Slots::new(DEFAULT_LIMIT))
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::time::Duration;

  fn leaked(limit: usize) -> &'static Slots {
    Box::leak(Box::new(Slots::new(limit)))
  }

  #[test]
  fn the_pool_holds_its_limit() {
    let pool = leaked(2);
    let a = pool.try_acquire().expect("first");
    let _b = pool.try_acquire().expect("second");
    assert!(pool.try_acquire().is_none(), "the third must wait");
    drop(a);
    assert!(pool.try_acquire().is_some(), "a released slot is reused");
  }

  #[test]
  fn the_limit_is_clamped() {
    let pool = leaked(2);
    assert_eq!(pool.set_limit(0), 1);
    assert_eq!(pool.set_limit(99), MAX_LIMIT);
    assert_eq!(pool.limit(), MAX_LIMIT);
  }

  #[test]
  fn a_lower_limit_keeps_running_installs_and_blocks_new_ones() {
    let pool = leaked(3);
    let a = pool.try_acquire().expect("a");
    let b = pool.try_acquire().expect("b");
    pool.set_limit(1);
    assert!(pool.try_acquire().is_none());
    drop(a);
    assert!(pool.try_acquire().is_none(), "one still runs, at the limit");
    drop(b);
    assert!(pool.try_acquire().is_some());
  }

  #[tokio::test]
  async fn a_higher_limit_wakes_a_waiting_install() {
    let pool = leaked(1);
    let _held = pool.try_acquire().expect("held");
    let waiter = tokio::spawn(async move { pool.acquire().await });
    tokio::task::yield_now().await;
    pool.set_limit(2);
    let slot = tokio::time::timeout(Duration::from_secs(5), waiter)
      .await
      .expect("woken")
      .expect("join");
    drop(slot);
  }

  #[tokio::test]
  async fn a_release_wakes_a_waiting_install() {
    let pool = leaked(1);
    let held = pool.try_acquire().expect("held");
    let waiter = tokio::spawn(async move { pool.acquire().await });
    tokio::task::yield_now().await;
    drop(held);
    tokio::time::timeout(Duration::from_secs(5), waiter)
      .await
      .expect("woken")
      .expect("join");
  }
}
