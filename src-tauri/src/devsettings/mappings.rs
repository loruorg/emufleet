//! Port mappings that an adbd restart drops, and putting them back.
//!
//! `adb root` and `adb unroot` restart adbd. The adb server removes the
//! forwards of a transport that goes away, and the reverse mappings live in
//! adbd itself, so both are gone after a root toggle. [`Mappings::capture`]
//! reads them before the restart and [`Mappings::restore`] adds back each one
//! that is missing after it.

use super::SettingsResult;
use crate::adb::Adb;
use crate::adb::forward::{self, Direction, SocketSpec};
use crate::adb::parse::ForwardEntry;
use crate::adb::serial::Serial;

/// The forward and reverse mappings of one device at one moment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mappings {
  forward: Vec<ForwardEntry>,
  reverse: Vec<ForwardEntry>,
}

impl Mappings {
  /// Read the device's mappings now.
  pub async fn capture(adb: &Adb, serial: &Serial) -> SettingsResult<Self> {
    Ok(Self {
      forward: forward::list(adb, serial, Direction::Forward).await?,
      reverse: forward::list(adb, serial, Direction::Reverse).await?,
    })
  }

  /// Add back each mapping from `self` that the device no longer has.
  /// Returns how many were added. A mapping that cannot be added again is
  /// logged and skipped, so one bad entry does not keep the others away.
  pub async fn restore(&self, adb: &Adb, serial: &Serial) -> SettingsResult<usize> {
    let now = Self::capture(adb, serial).await?;
    let mut restored = 0;
    for (direction, wanted, present) in [
      (Direction::Forward, &self.forward, &now.forward),
      (Direction::Reverse, &self.reverse, &now.reverse),
    ] {
      for entry in missing(wanted, present) {
        let (Ok(listen), Ok(connect)) = (
          SocketSpec::parse(&entry.local),
          SocketSpec::parse(&entry.remote),
        ) else {
          continue;
        };
        match forward::add(adb, serial, direction, &listen, &connect, false).await {
          Ok(_) => restored += 1,
          Err(error) => log::warn!(
            "could not add {} {} back on {serial}: {error}",
            entry.local,
            entry.remote
          ),
        }
      }
    }
    Ok(restored)
  }
}

/// The entries of `wanted` that `present` does not have, by listening socket.
/// Pure.
pub fn missing<'a>(wanted: &'a [ForwardEntry], present: &[ForwardEntry]) -> Vec<&'a ForwardEntry> {
  wanted
    .iter()
    .filter(|entry| !present.iter().any(|other| other.local == entry.local))
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  fn entry(local: &str, remote: &str) -> ForwardEntry {
    ForwardEntry {
      serial: "emulator-5554".to_string(),
      local: local.to_string(),
      remote: remote.to_string(),
    }
  }

  #[test]
  fn only_the_mappings_that_went_away_are_added_back() {
    let wanted = vec![entry("tcp:5000", "tcp:80"), entry("tcp:5001", "tcp:81")];
    let present = vec![entry("tcp:5001", "tcp:81")];
    let gone = missing(&wanted, &present);
    assert_eq!(gone, vec![&wanted[0]]);
  }

  #[test]
  fn nothing_is_added_when_all_mappings_are_still_there() {
    let wanted = vec![entry("tcp:5000", "tcp:80")];
    assert!(missing(&wanted, &wanted.clone()).is_empty());
    assert!(missing(&[], &wanted).is_empty());
  }
}
