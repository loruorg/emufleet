//! Console/adb port allocation for emulator instances.
//!
//! An Android emulator binds two TCP ports on loopback: an even *console* port
//! and the odd *adb* port immediately after it. `adb` finds emulators by
//! scanning that pair over a fixed range — verified in the shipped
//! `platform-tools` 37.0.0 binary, whose own help string reads
//! `$ADB_LOCAL_TRANSPORT_MAX_PORT max emulator scan port (default 5585, 16
//! emus)`. So a console port outside 5554..=5584 is invisible to a
//! default-configured adb server unless that variable is raised before the
//! server starts.
//!
//! The pool therefore hands out the **lowest free** console port first: the
//! sixteen slots every adb can see are used before any that need the override.
//!
//! What this replaces: a monotonic `next_port` counter that started above the
//! highest port ever persisted, added two on every start, and never reclaimed
//! anything. Four launches after a fresh install it had walked past 5584 and
//! every emulator became permanently invisible to adb.

use std::collections::BTreeSet;
use std::net::{Ipv4Addr, TcpListener};
use std::sync::Mutex;

/// Lowest console port an emulator may use. Below this, `adb` will not look.
pub const CONSOLE_PORT_MIN: u16 = 5554;
/// Highest console port the pool will hand out.
///
/// 5682 gives 65 slots. Everything above 5584 needs
/// `ADB_LOCAL_TRANSPORT_MAX_PORT` raised on the adb server before adb can see
/// it, which is why allocation always starts from the bottom.
pub const CONSOLE_PORT_MAX: u16 = 5682;
/// Highest console port a stock adb server scans without an env override.
pub const ADB_DEFAULT_SCAN_MAX: u16 = 5584;
/// Name of the adb environment variable that widens that scan.
pub const ADB_SCAN_MAX_ENV: &str = "ADB_LOCAL_TRANSPORT_MAX_PORT";

/// A console port and the adb port that belongs with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortPair {
  pub console: u16,
  pub adb: u16,
}

/// Every console port the pool may ever hand out, lowest first.
pub fn console_ports() -> impl Iterator<Item = u16> {
  (CONSOLE_PORT_MIN..=CONSOLE_PORT_MAX).step_by(2)
}

/// The adb port paired with a console port: always the next one up.
pub fn adb_port(console: u16) -> Option<u16> {
  console.checked_add(1)
}

/// True for an even port inside the pool's range.
pub fn is_console_port(port: u16) -> bool {
  port.is_multiple_of(2) && (CONSOLE_PORT_MIN..=CONSOLE_PORT_MAX).contains(&port)
}

/// The adb serial an emulator on this console port answers to.
pub fn serial_for(console: u16) -> String {
  format!("emulator-{console}")
}

/// The value `ADB_LOCAL_TRANSPORT_MAX_PORT` needs so an adb server scans the
/// whole pool. One past the top adb port, matching adb's own exclusive bound.
pub fn adb_scan_max_value() -> u16 {
  CONSOLE_PORT_MAX.saturating_add(1)
}

/// True when nothing is listening on `port` on loopback.
///
/// This is a real bind, not a connect: it proves the port can be taken rather
/// than merely that nobody answered a handshake. Rust sets `SO_REUSEADDR` on
/// Unix, so a socket merely lingering in `TIME_WAIT` does not count as busy,
/// while a live listener still does.
pub fn tcp_port_free(port: u16) -> bool {
  TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()
}

/// True when both halves of a console/adb pair are free.
pub fn pair_free(console: u16) -> bool {
  tcp_port_free(console) && adb_port(console).is_some_and(tcp_port_free)
}

/// The set of console ports this process has handed out.
///
/// Membership is only half the answer. Every allocation also *probes* the
/// candidate, so a port held by Android Studio, a stray orphan from a previous
/// run, or anything else on the machine is skipped even though this process
/// never handed it out.
#[derive(Debug, Default)]
pub struct PortPool {
  taken: Mutex<BTreeSet<u16>>,
}

impl PortPool {
  pub fn new() -> Self {
    Self::default()
  }

  /// Take the lowest console port that is neither already handed out nor busy
  /// on the machine.
  pub fn acquire(&self) -> Result<PortPair, String> {
    self.acquire_with(pair_free)
  }

  /// [`acquire`](Self::acquire) with the liveness probe injected, so the
  /// allocation policy can be tested without binding real sockets.
  pub fn acquire_with(&self, free: impl Fn(u16) -> bool) -> Result<PortPair, String> {
    let mut taken = self.taken.lock().map_err(|e| format!("port pool: {e}"))?;
    for console in console_ports() {
      if taken.contains(&console) || !free(console) {
        continue;
      }
      let Some(adb) = adb_port(console) else {
        continue;
      };
      if console > ADB_DEFAULT_SCAN_MAX {
        // Past this point a stock adb server has already stopped scanning, so
        // the emulator only shows up if this process started the server with
        // the widened range. Worth a line in the log when a fleet gets big.
        log::warn!(
          "console port {console} is above adb's default scan limit \
           ({ADB_DEFAULT_SCAN_MAX}); an adb server started without \
           {ADB_SCAN_MAX_ENV}={} will not see it",
          adb_scan_max_value()
        );
      }
      taken.insert(console);
      return Ok(PortPair { console, adb });
    }
    Err(format!(
      "no free emulator console port between {CONSOLE_PORT_MIN} and {CONSOLE_PORT_MAX}; \
       stop an emulator and try again"
    ))
  }

  /// Claim a specific console port, for adopting an emulator that is already
  /// running. `false` when the port is outside the pool or already claimed.
  pub fn reserve(&self, console: u16) -> bool {
    if !is_console_port(console) {
      return false;
    }
    match self.taken.lock() {
      Ok(mut taken) => taken.insert(console),
      Err(_) => false,
    }
  }

  /// Hand a console port back. `true` when it really was held.
  pub fn release(&self, console: u16) -> bool {
    match self.taken.lock() {
      Ok(mut taken) => taken.remove(&console),
      Err(_) => false,
    }
  }

  /// Every port currently held, in ascending order.
  pub fn taken_ports(&self) -> Vec<u16> {
    self
      .taken
      .lock()
      .map(|taken| taken.iter().copied().collect())
      .unwrap_or_default()
  }

  /// Drop every held port that is not in `keep`. This is what reconciliation
  /// uses to reclaim the ports of emulators that turned out not to exist.
  pub fn retain(&self, keep: &[u16]) {
    if let Ok(mut taken) = self.taken.lock() {
      taken.retain(|port| keep.contains(port));
    }
  }
}

#[cfg(test)]
mod tests {
  use super::{
    ADB_DEFAULT_SCAN_MAX, CONSOLE_PORT_MAX, CONSOLE_PORT_MIN, PortPool, adb_port,
    adb_scan_max_value, console_ports, is_console_port, pair_free, serial_for, tcp_port_free,
  };

  #[test]
  fn the_range_is_even_bounded_and_starts_where_adb_looks() {
    let ports: Vec<u16> = console_ports().collect();
    assert_eq!(ports.first().copied(), Some(CONSOLE_PORT_MIN));
    assert_eq!(ports.last().copied(), Some(CONSOLE_PORT_MAX));
    assert_eq!(ports.len(), 65);
    assert!(ports.iter().all(|p| p.is_multiple_of(2)));
    // The sixteen slots a stock adb server can see come first.
    assert!(ports[15] <= ADB_DEFAULT_SCAN_MAX);
  }

  #[test]
  fn adb_port_is_the_console_port_plus_one() {
    assert_eq!(adb_port(5554), Some(5555));
    assert_eq!(adb_port(u16::MAX), None);
    assert_eq!(adb_scan_max_value(), CONSOLE_PORT_MAX + 1);
  }

  #[test]
  fn console_port_validation_rejects_odd_and_out_of_range() {
    assert!(is_console_port(5554));
    assert!(is_console_port(5682));
    assert!(!is_console_port(5555), "odd ports are adb ports");
    assert!(!is_console_port(5552), "below the range adb scans");
    assert!(!is_console_port(5684), "above the pool");
  }

  #[test]
  fn a_serial_names_the_console_port() {
    assert_eq!(serial_for(5554), "emulator-5554");
    assert_eq!(serial_for(5682), "emulator-5682");
  }

  #[test]
  fn acquire_hands_out_the_lowest_free_port_first() {
    let pool = PortPool::new();
    let first = pool.acquire_with(|_| true).expect("first");
    let second = pool.acquire_with(|_| true).expect("second");
    assert_eq!(first.console, 5554);
    assert_eq!(first.adb, 5555);
    assert_eq!(second.console, 5556);
    assert_eq!(second.adb, 5557);
  }

  #[test]
  fn a_released_port_is_handed_out_again() {
    let pool = PortPool::new();
    let first = pool.acquire_with(|_| true).expect("first");
    let second = pool.acquire_with(|_| true).expect("second");
    assert!(pool.release(first.console));
    assert!(!pool.release(first.console), "releasing twice is a no-op");
    let third = pool.acquire_with(|_| true).expect("third");
    assert_eq!(third.console, first.console);
    assert!(pool.taken_ports().contains(&second.console));
  }

  #[test]
  fn a_busy_port_is_skipped_even_when_the_pool_never_handed_it_out() {
    let pool = PortPool::new();
    // Something else on the machine owns 5554 and 5556.
    let busy = |port: u16| !matches!(port, 5554 | 5556);
    let pair = pool.acquire_with(busy).expect("skips the busy ports");
    assert_eq!(pair.console, 5558);
    assert_eq!(
      pool.taken_ports(),
      vec![5558],
      "a port somebody else owns is skipped, not claimed"
    );
  }

  #[test]
  fn exhaustion_is_an_error_not_a_port_outside_the_range() {
    let pool = PortPool::new();
    for _ in console_ports() {
      pool.acquire_with(|_| true).expect("slot available");
    }
    let error = pool.acquire_with(|_| true).expect_err("pool is full");
    assert!(error.contains("5554"), "message names the range: {error}");
    assert!(error.contains("5682"), "message names the range: {error}");
  }

  #[test]
  fn every_port_busy_is_also_an_error() {
    let pool = PortPool::new();
    let error = pool.acquire_with(|_| false).expect_err("nothing free");
    assert!(error.contains("no free emulator console port"));
    assert!(pool.taken_ports().is_empty());
  }

  #[test]
  fn reserve_claims_a_specific_port_and_acquire_skips_it() {
    let pool = PortPool::new();
    assert!(pool.reserve(5554));
    assert!(!pool.reserve(5554), "already reserved");
    assert!(!pool.reserve(5555), "odd port is not a console port");
    assert!(!pool.reserve(4444), "outside the pool");
    let pair = pool.acquire_with(|_| true).expect("acquire");
    assert_eq!(pair.console, 5556);
    assert_eq!(pool.taken_ports(), vec![5554, 5556]);
  }

  #[test]
  fn retain_reclaims_everything_not_kept() {
    let pool = PortPool::new();
    for _ in 0..4 {
      pool.acquire_with(|_| true).expect("acquire");
    }
    assert_eq!(pool.taken_ports(), vec![5554, 5556, 5558, 5560]);
    pool.retain(&[5556, 5560]);
    assert_eq!(pool.taken_ports(), vec![5556, 5560]);
  }

  #[test]
  fn tcp_probe_sees_a_live_listener() {
    // Bind an ephemeral port so the test never collides with a real emulator.
    let listener =
      std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).expect("bind ephemeral");
    let port = listener.local_addr().expect("addr").port();
    assert!(!tcp_port_free(port), "a bound port must read as busy");
    drop(listener);
    assert!(tcp_port_free(port), "a released port must read as free");
  }

  #[test]
  fn pair_free_needs_both_halves() {
    let listener =
      std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).expect("bind ephemeral");
    let port = listener.local_addr().expect("addr").port();
    // Whichever half of the pair we happened to bind, the pair is not free.
    let console = if port.is_multiple_of(2) {
      port
    } else {
      port - 1
    };
    assert!(!pair_free(console));
  }
}
