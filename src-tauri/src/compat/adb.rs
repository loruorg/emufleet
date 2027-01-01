//! The address where adb finds an app, and with it Appium and Android Studio.
//!
//! An entry keeps its port, so a test script can name it. BareAPK listens on
//! 127.0.0.1 only and asks for the adb key of the user.

use super::model::Failure;
use std::collections::BTreeSet;
use std::net::{Ipv4Addr, TcpListener};
use std::ops::RangeInclusive;

/// Away from the ports from 5555 on, which adb looks at by itself.
const PORTS: RangeInclusive<u16> = 47500..=47999;

pub fn address(port: u16) -> String {
  format!("127.0.0.1:{port}")
}

/// Nothing listens on this port.
pub fn is_free(port: u16) -> bool {
  TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()
}

/// The port of an entry: the one it has, or the first free one when it has
/// none or another entry or program took it. `taken` are those of the others.
pub fn port(
  own: Option<u16>,
  taken: &BTreeSet<u16>,
  is_free: impl Fn(u16) -> bool,
) -> Result<u16, Failure> {
  own
    .into_iter()
    .chain(PORTS)
    .find(|port| !taken.contains(port) && is_free(*port))
    .ok_or_else(|| {
      Failure::other(format!(
        "The ports {} to {} are all in use, so adb cannot connect to this app. Close a program that uses them, or turn adb off for this app.",
        PORTS.start(),
        PORTS.end()
      ))
    })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_entry_keeps_its_port_until_another_has_it() {
    let taken = BTreeSet::from([47500, 47502]);
    assert_eq!(port(None, &taken, |_| true).expect("port"), 47501);
    assert_eq!(port(Some(47900), &taken, |_| true).expect("port"), 47900);
    assert_eq!(port(Some(47502), &taken, |_| true).expect("port"), 47501);
    let busy = |port| port != 47900 && port != 47501;
    assert_eq!(port(Some(47900), &taken, busy).expect("port"), 47503);
    assert!(port(Some(47900), &taken, |_| false).is_err());
    assert_eq!(address(47501), "127.0.0.1:47501");
  }
}
