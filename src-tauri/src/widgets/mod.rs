//! Live device state: battery, network shaping and cellular.
//!
//! Together these are the widget bar a fleet manager is judged on — the row of
//! controls that says a device is at 12% on a roaming EDGE link with two bars,
//! and lets a tester put it there in one click.
//!
//! Everything here is built on [`crate::console`] and adds no new way to reach
//! a device: each widget turns a typed, validated state struct into a
//! `Vec<Verb>`, and the command layer hands those to the console pool.
//!
//! # The shape every widget follows
//!
//! - A **state struct** with the emulator's own ranges checked in `validate`.
//! - A pure **`to_verbs`** that renders the console commands and sends nothing,
//!   so the whole planning half is unit-testable with no emulator running.
//! - A pure **parser** for the device's own reply, so the UI shows what the
//!   device says rather than what was last asked for.
//!
//! # Read-back is not uniform, and this module says so
//!
//! Measured on Android emulator 36.2.12.0:
//!
//! | widget   | read-back            | how                                  |
//! |----------|----------------------|--------------------------------------|
//! | battery  | complete             | `power display` reports all five     |
//! | network  | complete             | `network status` reports all four    |
//! | cellular | registration only    | `gsm status` reports voice and data  |
//!
//! For cellular, signal strength, meterness and the device's own number have no
//! console read path at all, and `gsm list` is dead on this build — it answered
//! the four bytes `OK\r\n` while a call was actively ringing. So
//! [`radio::RadioState`] keeps the confirmed half and the requested half in
//! separate fields rather than blending them into one hopeful number.
//!
//! # CDMA is verified but not yet reachable
//!
//! `cdma ssource` and `cdma prl_version` are real on this build, confirmed:
//!
//! ```text
//! $ adb -s emulator-5554 emu help cdma
//! allows you to change CDMA-related settings
//!
//! available sub-commands:
//!    cdma ssource          Set the current CDMA subscription source
//!    cdma prl_version      Dump the current PRL version
//!
//! $ adb -s emulator-5554 emu cdma ssource bogus
//! KO: Don't know source bogus
//! $ adb -s emulator-5554 emu cdma ssource nv        -> OK
//! $ adb -s emulator-5554 emu cdma ssource ruim      -> OK
//! $ adb -s emulator-5554 emu cdma prl_version       -> KO: missing argument, try 'cdma prl_version <version>'
//! ```
//!
//! Two things follow. `ssource` takes exactly `nv` or `ruim`, case-insensitively
//! (`sim` and `csim` are refused). And `prl_version` is **write-only despite
//! its own help text** saying "Dump the current PRL version": with no argument
//! it is an error, so there is no CDMA read path whatsoever. It also validates
//! nothing — `cdma prl_version abc` and `cdma prl_version -1` both answer `OK`.
//!
//! No `Verb` variant exists for either, and `console/verb.rs` is not this
//! module's to edit, so nothing here sends them. The exact addition is in this
//! agent's follow-ups; the facts are recorded above so they do not have to be
//! rediscovered against a live device.

pub mod biometrics;
pub mod geo;
pub mod network;
pub mod posture;
pub mod power;
pub mod radio;
pub mod sensors;

/// Split a `key: value` console reply line on its **first** colon.
///
/// First colon rather than last: `download speed:  0 bits/s (0.0 KB/s)` has one
/// colon and `AC: online` has one, but a future field carrying a time or a URL
/// would have more, and the key is always the part before the first.
///
/// Returns `None` when there is no colon at all, which is how `OK` and blank
/// lines are skipped by every parser here.
pub fn key_value(line: &str) -> Option<(&str, &str)> {
  let (key, value) = line.split_once(':')?;
  Some((key.trim(), value.trim()))
}

#[cfg(test)]
mod tests {
  use super::key_value;

  #[test]
  fn a_key_and_value_are_split_and_trimmed() {
    assert_eq!(key_value("AC: online"), Some(("AC", "online")));
    assert_eq!(
      key_value("  download speed:          0 bits/s (0.0 KB/s)"),
      Some(("download speed", "0 bits/s (0.0 KB/s)"))
    );
    assert_eq!(
      key_value("gsm data state:  home"),
      Some(("gsm data state", "home"))
    );
  }

  #[test]
  fn a_line_with_no_colon_is_skipped_rather_than_mangled() {
    assert_eq!(key_value("OK"), None);
    assert_eq!(key_value(""), None);
    assert_eq!(key_value("Current network status"), None);
  }

  /// The header line the network reply opens with has a trailing colon and an
  /// empty value; it must split cleanly rather than being treated as missing.
  #[test]
  fn a_trailing_colon_yields_an_empty_value() {
    assert_eq!(
      key_value("Current network status:"),
      Some(("Current network status", ""))
    );
  }

  #[test]
  fn only_the_first_colon_splits() {
    assert_eq!(
      key_value("note: see 12:30 for details"),
      Some(("note", "see 12:30 for details"))
    );
  }
}
