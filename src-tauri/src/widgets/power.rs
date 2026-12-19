//! Battery and charger simulation.
//!
//! The emulator's `power` command both **sets** and **reads** the guest's
//! battery, which makes this the one widget in this module with a complete
//! round trip: every setter here finishes by re-reading `power display`, so the
//! UI shows the device's own answer rather than what was last requested.
//!
//! # Verified against
//!
//! Android emulator **36.2.12.0**, live on `emulator-5554`. The sub-command
//! list, verbatim from `adb -s emulator-5554 emu help power`:
//!
//! ```text
//! allows to change battery and AC power status
//!
//! available sub-commands:
//!    power display          display battery and charger state
//!    power ac               set AC charging state
//!    power status           set battery status
//!    power present          set battery present state
//!    power health           set battery health state
//!    power capacity         set battery capacity state
//! ```
//!
//! and the accepted values, from each sub-command's own refusal:
//!
//! ```text
//! KO: Usage: "ac on" or "ac off"
//! KO: Usage: "status unknown|charging|discharging|not-charging|full"
//! KO: Usage: "present true" or "present false"
//! KO: Usage: "health unknown|good|overheat|dead|overvoltage|failure"
//! KO: Usage: "capacity <percentage>"
//! ```
//!
//! # The asymmetry that breaks naive parsers
//!
//! `power display` does **not** echo the words the setters take. Measured, by
//! setting each value and reading it straight back:
//!
//! | set with            | `power display` reports |
//! |---------------------|-------------------------|
//! | `ac on` / `ac off`  | `online` / `offline`    |
//! | `status not-charging` | `Not charging`        |
//! | `status charging`   | `Charging`              |
//! | `health failure`    | `Unspecified failure`   |
//! | `health overvoltage`| `Overvoltage`           |
//!
//! Two of those are not a case change: `not-charging` comes back with a space
//! instead of a hyphen, and `failure` comes back as a different word entirely.
//! A parser written from the setter's vocabulary reads both as unknown, and the
//! UI then shows a state the device is not in. [`parse_power_display`] is
//! written from the *reader's* vocabulary and accepts the setter's spellings
//! too, so a future build that tidies this up keeps working.

use super::key_value;
use crate::console::Verb;
use crate::console::verb::{BatteryHealth, BatteryStatus};
use serde::{Deserialize, Serialize};

/// The lowest battery percentage the emulator accepts.
pub const MIN_CAPACITY: u8 = 0;
/// The highest battery percentage the emulator accepts. `power capacity 101`
/// answers `KO: Usage: "capacity <percentage>"`.
pub const MAX_CAPACITY: u8 = 100;

/// The guest's whole battery and charger state, as the device reports it.
///
/// The read half of the widget. [`parse_power_display`] produces it and nothing
/// else does; the write half is [`BatteryPatch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatteryState {
  /// `AC: online` in `power display`; set with `power ac on|off`.
  pub ac_online: bool,
  pub status: BatteryStatus,
  pub health: BatteryHealth,
  /// Whether a battery is fitted at all. A device with `present: false`
  /// reports no battery to the guest, which is how a wired-power-only device
  /// is simulated.
  pub present: bool,
  /// Charge, 0-100.
  pub capacity: u8,
}

impl Default for BatteryState {
  /// A healthy, full, charging device — what a freshly booted AVD reports.
  fn default() -> Self {
    Self {
      ac_online: true,
      status: BatteryStatus::Charging,
      health: BatteryHealth::Good,
      present: true,
      capacity: MAX_CAPACITY,
    }
  }
}

/// A battery change: only the fields a caller actually set.
///
/// This is the write half of the widget; [`BatteryState`] is the read half.
/// The two are separate types on purpose, because pushing a whole state to move
/// one slider is not equivalent to pushing one field. Android's battery service
/// keeps deriving `status` from the charger while the emulator's overrides are
/// in force, so re-sending a stale `status` alongside a new `capacity` pins the
/// device to a value the user did not touch and did not see. A patch sends
/// exactly what was asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatteryPatch {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub ac_online: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub status: Option<BatteryStatus>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub health: Option<BatteryHealth>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub present: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub capacity: Option<u8>,
}

impl BatteryPatch {
  /// True when this patch would send nothing.
  ///
  /// Worth catching at the command layer: an empty patch that silently
  /// "succeeds" is indistinguishable from a UI that forgot to send its fields.
  pub fn is_empty(&self) -> bool {
    self.ac_online.is_none()
      && self.status.is_none()
      && self.health.is_none()
      && self.present.is_none()
      && self.capacity.is_none()
  }

  /// Reject anything the emulator would refuse.
  ///
  /// Only `capacity` has a range; the other three settable values are enums, so
  /// the type system already holds them to the emulator's vocabulary.
  pub fn validate(&self) -> Result<(), String> {
    match self.capacity {
      Some(capacity) => validate_capacity(capacity),
      None => Ok(()),
    }
  }

  /// The console commands for the fields that were set.
  ///
  /// Order is deliberate:
  ///
  /// 1. `present` first, because a battery that is not fitted makes every
  ///    other field meaningless — set it first and the rest land on a battery
  ///    that exists.
  /// 2. `ac` next, because Android's own battery service derives a plausible
  ///    charging status from the charger, and issuing `status` afterwards is
  ///    what makes the explicit choice win.
  /// 3. `status`, `health`, `capacity` last.
  ///
  /// Takes `self` by value because the type is `Copy`; there is nothing to
  /// borrow and clippy's `wrong_self_convention` says so.
  ///
  /// Pure: it builds commands and sends nothing.
  pub fn to_verbs(self) -> Vec<Verb> {
    let mut verbs = Vec::new();
    if let Some(present) = self.present {
      verbs.push(Verb::PowerPresent { present });
    }
    if let Some(on) = self.ac_online {
      verbs.push(Verb::PowerAc { on });
    }
    if let Some(status) = self.status {
      verbs.push(Verb::PowerStatus { status });
    }
    if let Some(health) = self.health {
      verbs.push(Verb::PowerHealth { health });
    }
    if let Some(percent) = self.capacity {
      verbs.push(Verb::PowerCapacity { percent });
    }
    verbs
  }
}

fn validate_capacity(capacity: u8) -> Result<(), String> {
  if capacity > MAX_CAPACITY {
    return Err(format!(
      "battery charge must be between {MIN_CAPACITY} and {MAX_CAPACITY} percent, not {capacity}"
    ));
  }
  Ok(())
}

/// Parse a `power display` reply.
///
/// The reply, captured verbatim from a live emulator:
///
/// ```text
/// AC: online
/// status: Charging
/// health: Good
/// present: true
/// capacity: 100
/// ```
///
/// Every field is required: a partial parse would hand the UI a default in
/// place of a real value, and a battery widget showing "Good / 100%" for a
/// device that never said so is worse than an error.
pub fn parse_power_display(lines: &[String]) -> Result<BatteryState, String> {
  let mut ac_online = None;
  let mut status = None;
  let mut health = None;
  let mut present = None;
  let mut capacity = None;

  for line in lines {
    let Some((key, value)) = key_value(line) else {
      // `OK` and any blank line land here. Skipping rather than failing keeps
      // the parser tolerant of a build that adds a header line.
      continue;
    };
    match key.to_ascii_lowercase().as_str() {
      "ac" => ac_online = Some(parse_ac(value)?),
      "status" => status = Some(parse_status(value)?),
      "health" => health = Some(parse_health(value)?),
      "present" => present = Some(parse_bool(value)?),
      "capacity" => capacity = Some(parse_capacity(value)?),
      _ => {}
    }
  }

  Ok(BatteryState {
    ac_online: ac_online.ok_or("the emulator's battery report had no 'AC:' line")?,
    status: status.ok_or("the emulator's battery report had no 'status:' line")?,
    health: health.ok_or("the emulator's battery report had no 'health:' line")?,
    present: present.ok_or("the emulator's battery report had no 'present:' line")?,
    capacity: capacity.ok_or("the emulator's battery report had no 'capacity:' line")?,
  })
}

/// `AC: online|offline`. The setter's own `on`/`off` are accepted too, so a
/// build that makes the two symmetric does not break this.
fn parse_ac(value: &str) -> Result<bool, String> {
  match value.to_ascii_lowercase().as_str() {
    "online" | "on" => Ok(true),
    "offline" | "off" => Ok(false),
    // Quote `value`, not the lowercased copy: an error exists to be compared
    // against what the tool printed, and a silently case-folded quotation
    // sends a reader looking for a line that is not there.
    _ => Err(format!(
      "the emulator reported an AC charger state this build does not recognise: '{value}'"
    )),
  }
}

fn parse_bool(value: &str) -> Result<bool, String> {
  match value.to_ascii_lowercase().as_str() {
    "true" | "yes" | "1" => Ok(true),
    "false" | "no" | "0" => Ok(false),
    _ => Err(format!(
      "the emulator reported a battery-present state this build does not recognise: '{value}'"
    )),
  }
}

fn parse_capacity(value: &str) -> Result<u8, String> {
  // Take the leading digits only: `capacity: 100` today, and a build that
  // appends a `%` tomorrow still parses.
  let digits: String = value.chars().take_while(char::is_ascii_digit).collect();
  let percent: u8 = digits.parse().map_err(|_| {
    format!("the emulator reported a battery charge that is not a number: '{value}'")
  })?;
  validate_capacity(percent)?;
  Ok(percent)
}

/// Map `power display`'s status word back to the setter's vocabulary.
///
/// Both spellings are accepted for every value. `Not charging` (with a space)
/// is what the emulator actually prints for `not-charging`; the hyphenated
/// form is here so the mapping survives a build that makes them match.
fn parse_status(value: &str) -> Result<BatteryStatus, String> {
  match value.to_ascii_lowercase().as_str() {
    "unknown" => Ok(BatteryStatus::Unknown),
    "charging" => Ok(BatteryStatus::Charging),
    "discharging" => Ok(BatteryStatus::Discharging),
    "not charging" | "not-charging" => Ok(BatteryStatus::NotCharging),
    "full" => Ok(BatteryStatus::Full),
    _ => Err(format!(
      "the emulator reported a battery status this build does not recognise: '{value}'"
    )),
  }
}

/// Map `power display`'s health word back to the setter's vocabulary.
///
/// `Unspecified failure` is what the emulator prints for `failure`; it is not
/// a case variant of anything, which is the whole reason this mapping is a
/// table rather than a lowercase comparison.
fn parse_health(value: &str) -> Result<BatteryHealth, String> {
  match value.to_ascii_lowercase().as_str() {
    "unknown" => Ok(BatteryHealth::Unknown),
    "good" => Ok(BatteryHealth::Good),
    "overheat" => Ok(BatteryHealth::Overheat),
    "dead" => Ok(BatteryHealth::Dead),
    "overvoltage" | "over voltage" => Ok(BatteryHealth::Overvoltage),
    "unspecified failure" | "failure" => Ok(BatteryHealth::Failure),
    _ => Err(format!(
      "the emulator reported a battery health this build does not recognise: '{value}'"
    )),
  }
}

#[cfg(test)]
mod tests {
  use super::{
    BatteryPatch, BatteryState, MAX_CAPACITY, parse_ac, parse_health, parse_power_display,
    parse_status,
  };
  use crate::console::Verb;
  use crate::console::verb::{BatteryHealth, BatteryStatus};

  fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_string).collect()
  }

  /// A patch that sets every field of a state. The read and write types are
  /// deliberately separate — `BatteryState` is what the device reports and
  /// `BatteryPatch` is what gets sent — so the tests build the bridge rather
  /// than the library shipping a conversion nothing calls.
  fn full_patch(state: BatteryState) -> BatteryPatch {
    BatteryPatch {
      ac_online: Some(state.ac_online),
      status: Some(state.status),
      health: Some(state.health),
      present: Some(state.present),
      capacity: Some(state.capacity),
    }
  }

  /// Captured verbatim from `adb -s emulator-5554 emu power display` on a live
  /// Android emulator 36.2.12.0. This fixture is the emulator's own output, not
  /// a guess at its shape.
  const LIVE_DISPLAY: &str =
    "AC: online\nstatus: Charging\nhealth: Good\npresent: true\ncapacity: 100\nOK";

  #[test]
  fn the_live_power_display_reply_parses() {
    let state = parse_power_display(&lines(LIVE_DISPLAY)).expect("parse");
    assert_eq!(
      state,
      BatteryState {
        ac_online: true,
        status: BatteryStatus::Charging,
        health: BatteryHealth::Good,
        present: true,
        capacity: 100,
      }
    );
  }

  /// The other captured reply: every field pushed away from its default, read
  /// straight back off the device.
  #[test]
  fn a_fully_overridden_battery_parses() {
    let state = parse_power_display(&lines(
      "AC: offline\nstatus: Discharging\nhealth: Overheat\npresent: false\ncapacity: 37\nOK",
    ))
    .expect("parse");
    assert_eq!(
      state,
      BatteryState {
        ac_online: false,
        status: BatteryStatus::Discharging,
        health: BatteryHealth::Overheat,
        present: false,
        capacity: 37,
      }
    );
  }

  /// The two words `power display` prints that are not the setter's words.
  /// Measured on the device: `status not-charging` reads back `Not charging`,
  /// and `health failure` reads back `Unspecified failure`. A parser built from
  /// the setter vocabulary alone gets both wrong.
  #[test]
  fn the_reader_vocabulary_differs_from_the_setter_vocabulary() {
    assert_eq!(
      parse_status("Not charging").expect("not charging"),
      BatteryStatus::NotCharging
    );
    assert_eq!(
      parse_health("Unspecified failure").expect("failure"),
      BatteryHealth::Failure
    );
  }

  /// Every value the emulator was observed to print, in the exact case it
  /// printed it. Setting each one and reading it back is how this table was
  /// produced, so a regression here is a regression against the device.
  #[test]
  fn every_observed_status_word_maps_back() {
    for (printed, expected) in [
      ("Unknown", BatteryStatus::Unknown),
      ("Charging", BatteryStatus::Charging),
      ("Discharging", BatteryStatus::Discharging),
      ("Not charging", BatteryStatus::NotCharging),
      ("Full", BatteryStatus::Full),
    ] {
      assert_eq!(parse_status(printed).expect(printed), expected, "{printed}");
    }
  }

  #[test]
  fn every_observed_health_word_maps_back() {
    for (printed, expected) in [
      ("Unknown", BatteryHealth::Unknown),
      ("Good", BatteryHealth::Good),
      ("Overheat", BatteryHealth::Overheat),
      ("Dead", BatteryHealth::Dead),
      ("Overvoltage", BatteryHealth::Overvoltage),
      ("Unspecified failure", BatteryHealth::Failure),
    ] {
      assert_eq!(parse_health(printed).expect(printed), expected, "{printed}");
    }
  }

  /// The setter spellings are accepted as well, so a build that makes the two
  /// vocabularies match does not turn every read into an error.
  #[test]
  fn the_setter_spellings_are_also_accepted() {
    assert_eq!(
      parse_status("not-charging").expect("hyphen"),
      BatteryStatus::NotCharging
    );
    assert_eq!(
      parse_health("failure").expect("failure"),
      BatteryHealth::Failure
    );
    assert!(parse_ac("on").expect("on"));
    assert!(!parse_ac("off").expect("off"));
  }

  #[test]
  fn ac_online_and_offline_are_not_confused() {
    // `offline` starts with `on`... which is exactly how a `starts_with`
    // implementation reads a discharging device as plugged in.
    assert!(parse_ac("online").expect("online"));
    assert!(!parse_ac("offline").expect("offline"));
    assert!(!parse_ac("Offline").expect("Offline"));
  }

  #[test]
  fn a_missing_field_is_an_error_rather_than_a_default() {
    let error =
      parse_power_display(&lines("AC: online\nstatus: Charging\nOK")).expect_err("partial");
    assert!(error.contains("health"), "{error}");
  }

  /// The error must quote the emulator's word as printed. Matching is
  /// case-insensitive because the reader and the setter disagree on case, but
  /// the message is not: a reader comparing the error against the console log
  /// needs the two to be the same string.
  #[test]
  fn an_unrecognised_word_is_quoted_in_the_case_the_emulator_used() {
    let error = parse_power_display(&lines(
      "AC: online\nstatus: Levitating\nhealth: Good\npresent: true\ncapacity: 5",
    ))
    .expect_err("bad status");
    assert!(error.contains("Levitating"), "{error}");

    let error = parse_power_display(&lines(
      "AC: Unplugged\nstatus: Full\nhealth: Good\npresent: true\ncapacity: 5",
    ))
    .expect_err("bad ac");
    assert!(error.contains("Unplugged"), "{error}");

    let error = parse_power_display(&lines(
      "AC: online\nstatus: Full\nhealth: Cracked\npresent: true\ncapacity: 5",
    ))
    .expect_err("bad health");
    assert!(error.contains("Cracked"), "{error}");

    let error = parse_power_display(&lines(
      "AC: online\nstatus: Full\nhealth: Good\npresent: Maybe\ncapacity: 5",
    ))
    .expect_err("bad present");
    assert!(error.contains("Maybe"), "{error}");
  }

  #[test]
  fn a_capacity_with_a_unit_suffix_still_parses() {
    let state = parse_power_display(&lines(
      "AC: online\nstatus: Full\nhealth: Good\npresent: true\ncapacity: 88%",
    ))
    .expect("parse");
    assert_eq!(state.capacity, 88);
  }

  #[test]
  fn an_out_of_range_capacity_from_the_device_is_refused() {
    let error = parse_power_display(&lines(
      "AC: online\nstatus: Full\nhealth: Good\npresent: true\ncapacity: 240",
    ))
    .expect_err("out of range");
    assert!(error.contains("100"), "{error}");
  }

  #[test]
  fn a_capacity_over_one_hundred_is_refused_before_it_is_sent() {
    let error = full_patch(BatteryState {
      capacity: 101,
      ..BatteryState::default()
    })
    .validate()
    .expect_err("101");
    assert!(
      error.contains("101"),
      "the message should name the value: {error}"
    );
    assert!(full_patch(BatteryState::default()).validate().is_ok());
    assert!(
      full_patch(BatteryState {
        capacity: 0,
        ..BatteryState::default()
      })
      .validate()
      .is_ok()
    );
  }

  #[test]
  fn a_full_state_renders_every_command_in_the_documented_order() {
    let verbs = full_patch(BatteryState {
      ac_online: false,
      status: BatteryStatus::Discharging,
      health: BatteryHealth::Overheat,
      present: true,
      capacity: 42,
    })
    .to_verbs();
    let rendered: Vec<String> = verbs.iter().map(Verb::render).collect();
    assert_eq!(
      rendered,
      vec![
        "power present true",
        "power ac off",
        "power status discharging",
        "power health overheat",
        "power capacity 42",
      ]
    );
  }

  /// A patch carrying every field renders all five commands, which is what a
  /// UI pushing a whole preset sends.
  #[test]
  fn a_complete_patch_renders_all_five_commands() {
    let patch = full_patch(BatteryState::default());
    assert!(!patch.is_empty());
    assert_eq!(patch.to_verbs().len(), 5);
  }

  /// The ordering claim in the doc comment, asserted rather than described:
  /// `present` before `ac`, and `ac` before `status`.
  #[test]
  fn present_is_set_before_the_charger_and_the_charger_before_the_status() {
    let verbs = full_patch(BatteryState::default()).to_verbs();
    let rendered: Vec<String> = verbs.iter().map(Verb::render).collect();
    let index = |needle: &str| {
      rendered
        .iter()
        .position(|line| line.starts_with(needle))
        .unwrap_or_else(|| panic!("no {needle} in {rendered:?}"))
    };
    assert!(index("power present") < index("power ac"));
    assert!(index("power ac") < index("power status"));
  }

  #[test]
  fn a_patch_sends_only_the_fields_it_carries() {
    let patch = BatteryPatch {
      capacity: Some(15),
      ..BatteryPatch::default()
    };
    let rendered: Vec<String> = patch.to_verbs().iter().map(Verb::render).collect();
    assert_eq!(rendered, vec!["power capacity 15"]);
  }

  #[test]
  fn a_patch_keeps_the_same_ordering_as_a_full_state() {
    let patch = BatteryPatch {
      capacity: Some(15),
      ac_online: Some(true),
      present: Some(false),
      ..BatteryPatch::default()
    };
    let rendered: Vec<String> = patch.to_verbs().iter().map(Verb::render).collect();
    assert_eq!(
      rendered,
      vec!["power present false", "power ac on", "power capacity 15"]
    );
  }

  #[test]
  fn an_empty_patch_is_recognised_as_empty() {
    assert!(BatteryPatch::default().is_empty());
    assert!(BatteryPatch::default().to_verbs().is_empty());
    assert!(
      !BatteryPatch {
        present: Some(true),
        ..BatteryPatch::default()
      }
      .is_empty()
    );
  }

  #[test]
  fn a_patch_validates_its_capacity() {
    assert!(
      BatteryPatch {
        capacity: Some(MAX_CAPACITY),
        ..BatteryPatch::default()
      }
      .validate()
      .is_ok()
    );
    assert!(
      BatteryPatch {
        capacity: Some(200),
        ..BatteryPatch::default()
      }
      .validate()
      .is_err()
    );
    // No capacity in the patch means nothing to range-check.
    assert!(BatteryPatch::default().validate().is_ok());
  }

  /// Every verb this module can produce must pass the console's own validation,
  /// or it would be rejected at the pool instead of here.
  #[test]
  fn every_generated_verb_passes_console_validation() {
    for status in [
      BatteryStatus::Unknown,
      BatteryStatus::Charging,
      BatteryStatus::Discharging,
      BatteryStatus::NotCharging,
      BatteryStatus::Full,
    ] {
      for health in [
        BatteryHealth::Unknown,
        BatteryHealth::Good,
        BatteryHealth::Overheat,
        BatteryHealth::Dead,
        BatteryHealth::Overvoltage,
        BatteryHealth::Failure,
      ] {
        for capacity in [0, 1, 50, MAX_CAPACITY] {
          let state = BatteryState {
            ac_online: true,
            status,
            health,
            present: true,
            capacity,
          };
          for verb in full_patch(state).to_verbs() {
            assert_eq!(verb.validate(), Ok(()), "{}", verb.render());
          }
        }
      }
    }
  }

  /// A round trip through the parser: render a state, pretend the device
  /// echoed it in its own vocabulary, and read it back to the same value.
  #[test]
  fn a_state_survives_a_round_trip_through_the_devices_own_words() {
    let original = BatteryState {
      ac_online: false,
      status: BatteryStatus::NotCharging,
      health: BatteryHealth::Failure,
      present: true,
      capacity: 7,
    };
    // Exactly what the device prints for those values, measured.
    let echoed = lines(
      "AC: offline\nstatus: Not charging\nhealth: Unspecified failure\npresent: true\ncapacity: 7\nOK",
    );
    assert_eq!(parse_power_display(&echoed).expect("parse"), original);
  }
}
