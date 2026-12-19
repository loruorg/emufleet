//! The property inspector, and a `setprop` that refuses what it cannot do.
//!
//! # Reading
//!
//! One bulk `getprop` returns everything — 541 lines on the Pixel_9a used for
//! this work — and [`crate::adb::parse::parse_getprop`] turns it into a map.
//! That parser is reused rather than reimplemented: it already handles the
//! three shapes a naive line-by-line reader gets wrong, including the real
//! multi-line value of `persist.sys.boot.reason.history`.
//!
//! # Writing, and why there is an allowlist at all
//!
//! Most properties simply cannot be written by the unprivileged `shell` user,
//! and the interesting part is *how* the refusals differ. Every prefix below
//! was tried on the live device rather than looked up:
//!
//! ```text
//! $ adb -s emulator-5554 shell setprop debug.emufleet.probe 1        → exit 0, reads back "1"
//! $ adb -s emulator-5554 shell setprop log.tag.EmuFleet 1            → exit 0, reads back "1"
//! $ adb -s emulator-5554 shell setprop persist.log.tag.EmuFleet 1    → exit 0, reads back "1"
//! $ adb -s emulator-5554 shell setprop debug.hwui.overdraw 1         → exit 0, reads back "1"
//!
//! $ adb -s emulator-5554 shell setprop persist.debug.emufleet 1      → exit 1
//! $ adb -s emulator-5554 shell setprop persist.sys.locale en-US      → exit 1
//! $ adb -s emulator-5554 shell setprop sys.emufleet 1                → exit 1
//! $ adb -s emulator-5554 shell setprop net.emufleet 1                → exit 1
//! $ adb -s emulator-5554 shell setprop dalvik.vm.heapsize 1          → exit 1
//! $ adb -s emulator-5554 shell setprop service.adb.tcp.port 1        → exit 1
//! $ adb -s emulator-5554 shell setprop ro.emufleet 1                 → exit 1
//! ```
//!
//! all of the failures with the same text:
//!
//! ```text
//! Failed to set property 'persist.sys.locale' to 'en-US'.
//! See dmesg for error reason.
//! ```
//!
//! `persist.debug.` being refused while `debug.` is allowed is the result most
//! worth recording: it is the one an educated guess gets wrong, and guessing is
//! how a settings screen ends up offering a field that can never save.
//!
//! The allowlist is therefore a **UI affordance, not a security boundary** —
//! everything runs as `shell` inside a disposable VM, and `adb_shell` is a
//! documented power-user surface anyway. Its job is to tell the user which
//! fields are editable *before* they type into one, and to explain the refusal
//! afterwards instead of showing a bare failure.
//!
//! # The four ways `setprop` says no, and why the exit code is not enough
//!
//! Captured verbatim from `emulator-5554` (Pixel_9a, API 36,
//! `/system/bin/setprop -> toolbox`, toybox 0.8.12-android), with
//! `; echo rc=$?` appended to each:
//!
//! ```text
//! $ setprop debug.emufleet.len <92 chars>
//! Value 'xxx…' is too long, 92 bytes vs a max of 92          ← rc=1, stderr
//!
//! $ setprop 'debug.emufleet.k!' 1
//! Invalid character '!' in name 'debug.emufleet.k!'          ← rc=1, stderr
//!
//! $ setprop ro.product.locale xx
//! Failed to set property 'ro.product.locale' to 'xx'.
//! See dmesg for error reason.                                ← rc=1
//!
//! $ setprop debug.emufleet.a b 1
//! usage: setprop NAME VALUE                                  ← rc=1, stdout
//! ```
//!
//! **Every one of them exits 1.** An earlier version of this comment claimed
//! the usage line arrived with exit status 0; it does not, and neither does any
//! other arity or name failure — one argument, three arguments and none all
//! print the usage line and exit 1. The transcript above was re-measured
//! against the device it names.
//!
//! What the exit code cannot do is say *which* failure happened, and that is
//! why [`parse_setprop_failure`] runs on the output of every call rather than
//! only on a non-zero status: `Denied` is an SELinux refusal the user can act
//! on, `TooLong` is a value they can shorten, and both look identical to a
//! caller reading only `rc`. Note also that the usage line is the *unquoted*
//! three-argument case: [`set_property`] sends its arguments with
//! [`Quoting::Quoted`], so a name containing a space arrives as a single
//! device-shell token and produces `Invalid character ' ' in name '…'` instead.
//! [`validate_property_key`] refuses such a name before it is ever sent, and
//! [`set_property`] reads the value back afterwards regardless.
//!
//! The value ceiling is exact and measured: **91 characters is accepted, 92 is
//! refused.** Android's own message says "92 bytes vs a max of 92" because the
//! platform's `PROP_VALUE_MAX` counts the NUL terminator.

use super::{SettingsError, SettingsResult};
use crate::adb::serial::Serial;
use crate::adb::shell::{self, Quoting};
use crate::adb::{Adb, SHELL_TIMEOUT};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The largest value `setprop` accepts. Measured: 91 succeeds, 92 is refused
/// with `is too long, 92 bytes vs a max of 92` — the platform's
/// `PROP_VALUE_MAX` of 92 counts the trailing NUL.
pub const MAX_PROPERTY_VALUE_BYTES: usize = 91;

/// A guard on the key length so a corrupt request cannot become a huge argv
/// entry. This is *our* bound, not a platform constant: the modern property
/// service does not enforce the historical 32-byte `PROP_NAME_MAX`, and no
/// real property on the test device comes close to this.
pub const MAX_PROPERTY_KEY_BYTES: usize = 128;

/// Prefixes the unprivileged `shell` user can write, each verified by a
/// round trip on the live device.
///
/// Order matters only for readability; matching is a plain prefix test.
pub const SHELL_WRITABLE_PREFIXES: &[&str] = &["debug.", "log.tag.", "persist.log.tag."];

/// The most results one search hands back. The whole map is only ~541 entries,
/// so this is a guard against a pathological device rather than routine paging.
pub const MAX_RESULTS: usize = 2000;

/// Whether a property can be written here, and by whom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Writability {
  /// Writable by the `shell` user. Verified for this prefix on a live device.
  Settable,
  /// `ro.` — set once at boot and immutable afterwards, for root as well.
  ReadOnly,
  /// Refused for `shell`. It may be writable as root, which this image does
  /// not offer.
  NeedsRoot,
}

impl Writability {
  /// True when this app will let the user edit it.
  pub fn is_editable(self) -> bool {
    matches!(self, Self::Settable)
  }
}

/// Classify a property key. Pure.
///
/// `ro.` is checked first and deliberately: `ro.` properties are write-once at
/// boot, so calling them "needs root" would be wrong in a way that matters —
/// it implies a rooted device could change them, and nothing can.
pub fn classify_property(key: &str) -> Writability {
  if key.starts_with("ro.") {
    return Writability::ReadOnly;
  }
  if SHELL_WRITABLE_PREFIXES
    .iter()
    .any(|prefix| key.starts_with(prefix))
  {
    return Writability::Settable;
  }
  Writability::NeedsRoot
}

/// One property, as the inspector shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PropertyEntry {
  pub key: String,
  pub value: String,
  pub writability: Writability,
}

/// The answer to one search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PropertySnapshot {
  pub entries: Vec<PropertyEntry>,
  /// How many properties the device has in total, before filtering.
  pub total: usize,
  /// How many matched, before [`MAX_RESULTS`] was applied.
  pub matched: usize,
  /// True when `matched` exceeded [`MAX_RESULTS`] and the list was cut.
  pub truncated: bool,
}

/// Which properties a search should consider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PropertyFilter {
  /// Everything.
  #[default]
  All,
  /// Only the ones this device will actually let us write.
  EditableOnly,
}

/// Search the property map. Pure.
///
/// The query matches a key **or** a value, case-insensitively. Matching values
/// too is what makes the inspector useful for the thing people actually do
/// with it: finding which property holds a fingerprint they can see, rather
/// than guessing at its name.
///
/// Results keep the map's key order, which is sorted — `parse_getprop` returns
/// a `BTreeMap` — so the same search always returns the same list.
pub fn filter_properties(
  props: &BTreeMap<String, String>,
  query: &str,
  filter: PropertyFilter,
) -> PropertySnapshot {
  let needle = query.trim().to_ascii_lowercase();
  let mut matched = 0usize;
  let mut entries = Vec::new();

  for (key, value) in props {
    let writability = classify_property(key);
    if filter == PropertyFilter::EditableOnly && !writability.is_editable() {
      continue;
    }
    if !needle.is_empty()
      && !key.to_ascii_lowercase().contains(&needle)
      && !value.to_ascii_lowercase().contains(&needle)
    {
      continue;
    }
    matched += 1;
    if entries.len() < MAX_RESULTS {
      entries.push(PropertyEntry {
        key: key.clone(),
        value: value.clone(),
        writability,
      });
    }
  }

  PropertySnapshot {
    truncated: matched > entries.len(),
    entries,
    total: props.len(),
    matched,
  }
}

/// Validate a property key before it reaches `setprop`. Pure.
///
/// The space case is the one that matters, though not for the reason this
/// comment used to give. `set_property` quotes its arguments, so `a b` reaches
/// the device as one token and `setprop` answers
/// `Invalid character ' ' in name 'a b'` (exit 1). Unquoted it would split into
/// three arguments and answer `usage: setprop NAME VALUE` (also exit 1).
/// Either way the write does not happen, and refusing the name here means the
/// user is told which character was wrong instead of being shown a usage line.
pub fn validate_property_key(key: &str) -> Result<String, SettingsError> {
  let trimmed = key.trim();
  let invalid = |reason: &str| SettingsError::Invalid {
    field: "property name",
    value: trimmed.chars().take(MAX_PROPERTY_KEY_BYTES).collect(),
    reason: reason.to_string(),
  };
  if trimmed.is_empty() {
    return Err(invalid("a property name cannot be empty"));
  }
  if trimmed.len() > MAX_PROPERTY_KEY_BYTES {
    return Err(invalid(&format!(
      "longer than {MAX_PROPERTY_KEY_BYTES} characters, which no real property is"
    )));
  }
  if let Some(bad) = trimmed
    .chars()
    .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
  {
    // The device's own wording, so the message matches what a user sees if
    // they run setprop themselves.
    return Err(invalid(&format!(
      "invalid character {bad:?} in name. Property names use letters, digits, dots, dashes and \
       underscores"
    )));
  }
  if trimmed.starts_with('.') || trimmed.ends_with('.') || trimmed.contains("..") {
    return Err(invalid(
      "dots separate sections; they cannot start, end or double up",
    ));
  }
  Ok(trimmed.to_string())
}

/// Validate a property value before it reaches `setprop`. Pure.
///
/// Not trimmed: leading and trailing spaces are legal in a property value and
/// silently removing them would write something other than what was asked for.
/// An empty value is legal too — it is how a property is cleared.
pub fn validate_property_value(value: &str) -> Result<String, SettingsError> {
  let invalid = |reason: &str| SettingsError::Invalid {
    field: "property value",
    value: value.chars().take(MAX_PROPERTY_VALUE_BYTES).collect(),
    reason: reason.to_string(),
  };
  if value.len() > MAX_PROPERTY_VALUE_BYTES {
    return Err(invalid(&format!(
      "{} bytes, and the device refuses anything past {MAX_PROPERTY_VALUE_BYTES}",
      value.len()
    )));
  }
  if let Some(bad) = value.chars().find(|c| c.is_control()) {
    return Err(invalid(&format!(
      "it contains {bad:?}; a property value is a single line of text"
    )));
  }
  Ok(value.to_string())
}

/// How `setprop` refused. Pure classification of its output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SetpropRefusal {
  /// `Value '…' is too long, 92 bytes vs a max of 92`.
  TooLong { bytes: usize, max: usize },
  /// `Invalid character '!' in name 'debug.x!'`.
  InvalidCharacter { character: String, name: String },
  /// `Failed to set property 'X' to 'Y'. See dmesg for error reason.` — the
  /// SELinux refusal, which is what everything outside the allowlist gives.
  Denied { name: String },
  /// `usage: setprop NAME VALUE`, printed on **stdout** with exit status 1.
  /// The wrong-arity answer: too few arguments, or too many because an
  /// unquoted name contained a space.
  Usage,
  /// Something not recognised. The text is kept rather than guessed at.
  Other(String),
}

/// Classify `setprop` output. Pure.
///
/// Called on *every* run, not only on a non-zero exit. Not because any of these
/// arrives with a zero status — measured on API 36, all four exit 1 — but
/// because the status alone cannot say *which* of them happened, and the four
/// need four different things from the user: shorten the value, fix the name,
/// accept that the property needs root, or check the arguments.
pub fn parse_setprop_failure(text: &str) -> Option<SetpropRefusal> {
  let trimmed = text.trim();
  if trimmed.is_empty() {
    return None;
  }

  if trimmed.starts_with("usage: setprop") {
    return Some(SetpropRefusal::Usage);
  }
  if let Some(rest) = trimmed.split("is too long,").nth(1) {
    let numbers: Vec<usize> = rest
      .split(|c: char| !c.is_ascii_digit())
      .filter(|token| !token.is_empty())
      .filter_map(|token| token.parse().ok())
      .collect();
    return Some(SetpropRefusal::TooLong {
      bytes: numbers.first().copied().unwrap_or(0),
      max: numbers.get(1).copied().unwrap_or(0),
    });
  }
  if trimmed.starts_with("Invalid character") {
    return Some(SetpropRefusal::InvalidCharacter {
      character: between(trimmed, '\'', 0).unwrap_or_default(),
      name: between(trimmed, '\'', 1).unwrap_or_default(),
    });
  }
  if trimmed.starts_with("Failed to set property") {
    return Some(SetpropRefusal::Denied {
      name: between(trimmed, '\'', 0).unwrap_or_default(),
    });
  }
  Some(SetpropRefusal::Other(
    trimmed.lines().next().unwrap_or(trimmed).to_string(),
  ))
}

/// The `index`-th single-quoted run in `text`.
fn between(text: &str, quote: char, index: usize) -> Option<String> {
  text
    .split(quote)
    .skip(1)
    .step_by(2)
    .nth(index)
    .map(str::to_string)
}

/// Turn a refusal into something the user can act on. Pure.
pub fn explain_refusal(key: &str, refusal: &SetpropRefusal) -> String {
  match refusal {
    SetpropRefusal::TooLong { bytes, max } => format!(
      "The device refused the value: {bytes} bytes, and it allows at most {} (its limit of {max} \
       counts the terminating NUL).",
      max.saturating_sub(1)
    ),
    SetpropRefusal::InvalidCharacter { character, name } => {
      format!("The device rejected the name {name:?}: invalid character {character:?}.")
    }
    SetpropRefusal::Denied { .. } => format!(
      "The device refused to set {key}. Only {} can be written by the adb shell user; everything \
       else needs root, which a Play Store system image never grants.",
      SHELL_WRITABLE_PREFIXES.join(", ")
    ),
    SetpropRefusal::Usage => format!(
      "setprop printed its usage instead of writing {key}, which happens when the name or value \
       splits into extra arguments. Nothing was changed."
    ),
    SetpropRefusal::Other(text) => format!("The device said: {text}"),
  }
}

// ---------------------------------------------------------------------------
// IO
// ---------------------------------------------------------------------------

/// Every property on the device.
pub async fn read_properties(
  adb: &Adb,
  serial: &Serial,
) -> SettingsResult<BTreeMap<String, String>> {
  Ok(shell::getprop_all(adb, serial).await?)
}

/// Write one property, then prove it took.
///
/// Refuses up front anything the allowlist says cannot work, so the user gets
/// an explanation instead of a device-side failure. `root` is whether adbd runs
/// as root: then a property outside the allowlist is sent too. The read-back
/// afterwards is what catches the rest: any property the platform accepts,
/// reports no error for, and then ignores.
pub async fn set_property(
  adb: &Adb,
  serial: &Serial,
  key: &str,
  value: &str,
  root: bool,
) -> SettingsResult<PropertyEntry> {
  let key = validate_property_key(key)?;
  let value = validate_property_value(value)?;
  let writability = classify_property(&key);

  match writability {
    Writability::Settable => {}
    Writability::NeedsRoot if root => {}
    Writability::ReadOnly => {
      return Err(SettingsError::Invalid {
        field: "property name",
        value: key.clone(),
        reason: "ro.* properties are written once when the device boots and cannot be changed \
                 afterwards, even as root"
          .to_string(),
      });
    }
    Writability::NeedsRoot => {
      return Err(SettingsError::NeedsRoot {
        what: format!("Writing {key}"),
        why: format!(
          "The adb shell user can only write {}. Everything else is refused by the device with \
           \"Failed to set property\".",
          SHELL_WRITABLE_PREFIXES.join(", ")
        ),
      });
    }
  }

  let captured = shell::run(
    adb,
    serial,
    &["setprop".to_string(), key.clone(), value.clone()],
    Quoting::Quoted,
    SHELL_TIMEOUT,
  )
  .await?;

  // Deliberately before the exit-code check. Not because any refusal exits
  // zero — none does — but because the exit code says only "something failed",
  // and the message is what names the cause. Reading the status first would
  // replace four actionable explanations with one "exit Some(1)".
  if let Some(refusal) = parse_setprop_failure(&captured.combined_text()) {
    return Err(SettingsError::Tool(explain_refusal(&key, &refusal)));
  }
  if !captured.success() {
    return Err(SettingsError::Tool(format!(
      "setprop {key} failed on {serial} with no message (exit {:?}).",
      captured.code
    )));
  }

  // Read back from the bulk form: `getprop <key>` output is trimmed, so a
  // value with a space at either end would never compare equal.
  let observed = read_properties(adb, serial)
    .await?
    .remove(&key)
    .unwrap_or_default();
  if observed == value {
    return Ok(PropertyEntry {
      key,
      value: observed,
      writability,
    });
  }
  Err(SettingsError::NotApplied {
    what: key.clone(),
    requested: value,
    observed: if observed.is_empty() {
      "(unset)".to_string()
    } else {
      observed
    },
    hint: format!(
      "The device reported no error. Read it yourself with: adb -s {serial} shell getprop {key}"
    ),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn props(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
      .iter()
      .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
      .collect()
  }

  // -- classification -----------------------------------------------------

  /// C16: the read-back comes from the bulk form, which keeps a space at
  /// either end of a value, so such a value compares equal to what was sent.
  #[test]
  fn the_bulk_read_keeps_spaces_at_the_ends_of_a_value() {
    let map = crate::adb::parse::parse_getprop("[debug.x]: [ padded ]\n[debug.y]: []\n");
    assert_eq!(map.get("debug.x").map(String::as_str), Some(" padded "));
    assert_eq!(map.get("debug.y").map(String::as_str), Some(""));
  }

  /// Every one of these was written successfully on the live device.
  #[test]
  fn the_prefixes_that_worked_on_the_device_are_settable() {
    for key in [
      "debug.emufleet.probe",
      "debug.hwui.overdraw",
      "debug.layout",
      "log.tag.EmuFleet",
      "persist.log.tag.EmuFleet",
    ] {
      assert_eq!(classify_property(key), Writability::Settable, "{key}");
    }
  }

  /// Every one of these was refused on the live device with
  /// `Failed to set property`.
  #[test]
  fn the_prefixes_the_device_refused_need_root() {
    for key in [
      "persist.debug.emufleet",
      "persist.sys.locale",
      "persist.sys.timezone",
      "sys.emufleet",
      "net.emufleet",
      "dalvik.vm.heapsize",
      "service.adb.tcp.port",
      "vendor.something",
    ] {
      assert_eq!(classify_property(key), Writability::NeedsRoot, "{key}");
    }
  }

  /// The result an educated guess gets wrong: `debug.` is writable but
  /// `persist.debug.` is not. Measured, not assumed.
  #[test]
  fn persist_debug_is_not_writable_even_though_debug_is() {
    assert_eq!(classify_property("debug.x"), Writability::Settable);
    assert_eq!(
      classify_property("persist.debug.x"),
      Writability::NeedsRoot,
      "persist.debug. was refused on the device even though debug. was allowed"
    );
  }

  /// `ro.` is write-once at boot, so calling it "needs root" would imply a
  /// rooted device could change it. Nothing can.
  #[test]
  fn ro_properties_are_read_only_rather_than_root_gated() {
    for key in ["ro.product.locale", "ro.build.fingerprint", "ro.emufleet"] {
      assert_eq!(classify_property(key), Writability::ReadOnly, "{key}");
    }
    assert!(!Writability::ReadOnly.is_editable());
    assert!(!Writability::NeedsRoot.is_editable());
    assert!(Writability::Settable.is_editable());
  }

  /// A property that merely *contains* a writable prefix is not writable.
  #[test]
  fn a_prefix_must_be_at_the_start() {
    assert_eq!(
      classify_property("persist.sys.debug.x"),
      Writability::NeedsRoot
    );
    assert_eq!(classify_property("my.debug.x"), Writability::NeedsRoot);
    assert_eq!(classify_property("xlog.tag.Foo"), Writability::NeedsRoot);
  }

  // -- search -------------------------------------------------------------

  fn sample() -> BTreeMap<String, String> {
    props(&[
      (
        "ro.build.fingerprint",
        "google/sdk_gphone64_arm64/emu64a:16",
      ),
      ("ro.product.locale", "en-US"),
      ("persist.sys.timezone", "Asia/Yerevan"),
      ("debug.hwui.overdraw", "false"),
      ("log.tag.EmuFleet", "V"),
      ("net.dns1", "10.0.2.3"),
    ])
  }

  #[test]
  fn an_empty_query_returns_everything_in_key_order() {
    let snapshot = filter_properties(&sample(), "", PropertyFilter::All);
    assert_eq!(snapshot.total, 6);
    assert_eq!(snapshot.matched, 6);
    assert!(!snapshot.truncated);
    let keys: Vec<&str> = snapshot.entries.iter().map(|e| e.key.as_str()).collect();
    let mut sorted = keys.clone();
    sorted.sort_unstable();
    assert_eq!(keys, sorted, "results must be stably ordered");
  }

  #[test]
  fn a_query_matches_a_key() {
    let snapshot = filter_properties(&sample(), "timezone", PropertyFilter::All);
    assert_eq!(snapshot.matched, 1);
    assert_eq!(snapshot.entries[0].key, "persist.sys.timezone");
  }

  /// The thing people actually do with a property inspector: search for the
  /// value they can see and find out which property holds it.
  #[test]
  fn a_query_matches_a_value_as_well_as_a_key() {
    let snapshot = filter_properties(&sample(), "Yerevan", PropertyFilter::All);
    assert_eq!(snapshot.matched, 1);
    assert_eq!(snapshot.entries[0].key, "persist.sys.timezone");

    let by_value = filter_properties(&sample(), "10.0.2.3", PropertyFilter::All);
    assert_eq!(by_value.entries[0].key, "net.dns1");
  }

  #[test]
  fn search_is_case_insensitive_on_both_sides() {
    assert_eq!(
      filter_properties(&sample(), "TIMEZONE", PropertyFilter::All).matched,
      1
    );
    assert_eq!(
      filter_properties(&sample(), "yerevan", PropertyFilter::All).matched,
      1
    );
    assert_eq!(
      filter_properties(&sample(), "  Timezone  ", PropertyFilter::All).matched,
      1
    );
  }

  #[test]
  fn a_query_matching_nothing_returns_an_empty_result_not_everything() {
    let snapshot = filter_properties(&sample(), "no-such-property", PropertyFilter::All);
    assert_eq!(snapshot.matched, 0);
    assert!(snapshot.entries.is_empty());
    assert_eq!(snapshot.total, 6, "the total is still the device's total");
  }

  #[test]
  fn the_editable_filter_keeps_only_what_can_actually_be_written() {
    let snapshot = filter_properties(&sample(), "", PropertyFilter::EditableOnly);
    let keys: Vec<&str> = snapshot.entries.iter().map(|e| e.key.as_str()).collect();
    assert_eq!(keys, vec!["debug.hwui.overdraw", "log.tag.EmuFleet"]);
    assert!(
      snapshot.entries.iter().all(|e| e.writability.is_editable()),
      "the filter must not leak a read-only property"
    );
    assert_eq!(snapshot.total, 6);
  }

  #[test]
  fn the_two_filters_compose() {
    let snapshot = filter_properties(&sample(), "debug", PropertyFilter::EditableOnly);
    assert_eq!(snapshot.matched, 1);
    assert_eq!(snapshot.entries[0].key, "debug.hwui.overdraw");
  }

  #[test]
  fn every_entry_carries_its_writability() {
    let snapshot = filter_properties(&sample(), "", PropertyFilter::All);
    let by_key = |key: &str| {
      snapshot
        .entries
        .iter()
        .find(|e| e.key == key)
        .unwrap_or_else(|| panic!("{key} missing"))
        .writability
    };
    assert_eq!(by_key("ro.product.locale"), Writability::ReadOnly);
    assert_eq!(by_key("debug.hwui.overdraw"), Writability::Settable);
    assert_eq!(by_key("net.dns1"), Writability::NeedsRoot);
  }

  #[test]
  fn a_huge_map_is_cut_at_the_ceiling_and_says_so() {
    let big: BTreeMap<String, String> = (0..MAX_RESULTS + 25)
      .map(|i| (format!("debug.k{i:05}"), "1".to_string()))
      .collect();
    let snapshot = filter_properties(&big, "", PropertyFilter::All);
    assert_eq!(snapshot.entries.len(), MAX_RESULTS);
    assert_eq!(snapshot.matched, MAX_RESULTS + 25);
    assert!(snapshot.truncated);
  }

  /// The real device's multi-line `persist.sys.boot.reason.history` must
  /// survive the inspector intact, and be findable by a line other than its
  /// first.
  #[test]
  fn a_multi_line_value_is_preserved_and_searchable() {
    let map = props(&[(
      "persist.sys.boot.reason.history",
      "reboot,1787964113\nreboot,1784582877\nreboot,factory_reset,1773645646",
    )]);
    let snapshot = filter_properties(&map, "factory_reset", PropertyFilter::All);
    assert_eq!(snapshot.matched, 1);
    assert!(snapshot.entries[0].value.contains('\n'));
    assert_eq!(snapshot.entries[0].value.lines().count(), 3);
  }

  // -- key and value validation -------------------------------------------

  #[test]
  fn real_property_names_are_accepted() {
    for key in [
      "debug.hwui.overdraw",
      "log.tag.EmuFleet",
      "ro.build.version.sdk",
      "net.dns1",
      "a_b-c.d",
    ] {
      assert_eq!(validate_property_key(key).expect("valid"), key);
    }
  }

  /// Quoted, `setprop 'debug.emufleet.a b' 1` answers
  /// `Invalid character ' ' in name 'debug.emufleet.a b'`; unquoted it answers
  /// `usage: setprop NAME VALUE`. Both exit 1 and neither writes anything, so
  /// the name is refused here where the message can name the character.
  #[test]
  fn a_name_containing_a_space_is_refused_before_it_reaches_the_device() {
    let error = validate_property_key("debug.emufleet.a b").expect_err("must refuse");
    assert!(error.to_string().contains("invalid character"), "{error}");
  }

  #[test]
  fn a_name_with_a_character_the_device_rejects_is_refused_here_first() {
    for bad in [
      "debug.emufleet.k!",
      "debug.$x",
      "debug.x;reboot",
      "debug.x\nsetprop ro.x 1",
    ] {
      assert!(
        validate_property_key(bad).is_err(),
        "{bad:?} must be refused"
      );
    }
  }

  /// A key pasted from a terminal arrives with a trailing newline. Trimming it
  /// is deliberate; a newline *inside* the key is still refused, above.
  #[test]
  fn surrounding_whitespace_on_a_key_is_trimmed_not_refused() {
    assert_eq!(
      validate_property_key(" debug.x\n").expect("valid"),
      "debug.x"
    );
  }

  #[test]
  fn empty_and_malformed_dot_structures_are_refused() {
    for bad in ["", "   ", ".debug.x", "debug.x.", "debug..x"] {
      assert!(
        validate_property_key(bad).is_err(),
        "{bad:?} must be refused"
      );
    }
  }

  #[test]
  fn an_absurdly_long_name_is_refused_before_it_reaches_argv() {
    let error =
      validate_property_key(&"d".repeat(MAX_PROPERTY_KEY_BYTES + 1)).expect_err("too long");
    let SettingsError::Invalid { value, .. } = error else {
      panic!("expected Invalid");
    };
    assert!(value.len() <= MAX_PROPERTY_KEY_BYTES);
  }

  /// The exact boundary, measured on the device: 91 accepted, 92 refused.
  #[test]
  fn the_value_ceiling_matches_what_the_device_measured() {
    let ok = "x".repeat(MAX_PROPERTY_VALUE_BYTES);
    assert_eq!(validate_property_value(&ok).expect("91 is accepted"), ok);
    let too_long = "x".repeat(MAX_PROPERTY_VALUE_BYTES + 1);
    let error = validate_property_value(&too_long).expect_err("92 is refused");
    assert!(error.to_string().contains("92"), "{error}");
    assert!(error.to_string().contains("91"), "{error}");
  }

  /// Clearing a property is a legitimate write, so an empty value must pass.
  #[test]
  fn an_empty_value_is_allowed_because_that_is_how_a_property_is_cleared() {
    assert_eq!(validate_property_value("").expect("valid"), "");
  }

  /// Trimming would write something other than what was asked for.
  #[test]
  fn surrounding_spaces_in_a_value_are_preserved_not_trimmed() {
    assert_eq!(validate_property_value("  a  ").expect("valid"), "  a  ");
  }

  #[test]
  fn a_newline_in_a_value_is_refused() {
    for bad in ["a\nb", "a\rb", "a\tb", "a\0b"] {
      assert!(
        validate_property_value(bad).is_err(),
        "{bad:?} must be refused"
      );
    }
  }

  // -- refusal parsing ----------------------------------------------------
  //
  // Every fixture below is verbatim device output captured on 2026-08-29.

  #[test]
  fn a_clean_run_is_not_a_refusal() {
    assert_eq!(parse_setprop_failure(""), None);
    assert_eq!(parse_setprop_failure("   \n  "), None);
  }

  #[test]
  fn the_too_long_message_yields_both_numbers() {
    let text = format!(
      "Value '{}' is too long, 92 bytes vs a max of 92",
      "x".repeat(92)
    );
    assert_eq!(
      parse_setprop_failure(&text),
      Some(SetpropRefusal::TooLong { bytes: 92, max: 92 })
    );
  }

  #[test]
  fn the_invalid_character_message_yields_the_character_and_the_name() {
    assert_eq!(
      parse_setprop_failure("Invalid character '!' in name 'debug.emufleet.k!'"),
      Some(SetpropRefusal::InvalidCharacter {
        character: "!".to_string(),
        name: "debug.emufleet.k!".to_string(),
      })
    );
  }

  #[test]
  fn the_selinux_refusal_yields_the_property_name() {
    assert_eq!(
      parse_setprop_failure(
        "Failed to set property 'persist.sys.locale' to 'en-US'.\nSee dmesg for error reason."
      ),
      Some(SetpropRefusal::Denied {
        name: "persist.sys.locale".to_string(),
      })
    );
  }

  /// The wrong-arity answer. It arrives on stdout with exit status 1, like
  /// every other refusal — what makes it worth classifying is that the exit
  /// code alone cannot tell it apart from the other three.
  #[test]
  fn the_usage_line_is_recognised_as_a_failure() {
    assert_eq!(
      parse_setprop_failure("usage: setprop NAME VALUE"),
      Some(SetpropRefusal::Usage)
    );
  }

  /// What a **quoted** name containing a space actually produces, measured on
  /// `emulator-5554` (API 36, toybox 0.8.12-android):
  ///
  /// ```text
  /// $ setprop 'debug.emufleet.a b' 1; echo rc=$?
  /// Invalid character ' ' in name 'debug.emufleet.a b'
  /// rc=1
  /// ```
  ///
  /// `set_property` sends its arguments with `Quoting::Quoted`, so this — not
  /// the usage line — is the message that path can ever see from a space.
  #[test]
  fn a_quoted_name_with_a_space_reports_the_character_not_the_usage_line() {
    assert_eq!(
      parse_setprop_failure("Invalid character ' ' in name 'debug.emufleet.a b'"),
      Some(SetpropRefusal::InvalidCharacter {
        character: " ".to_string(),
        name: "debug.emufleet.a b".to_string(),
      })
    );
  }

  /// This module documented a transcript that does not reproduce: it claimed
  /// `setprop 'debug.emufleet.a b' 1` printed `usage: setprop NAME VALUE` and
  /// exited **0**, and made that the stated reason `parse_setprop_failure` runs
  /// before the exit-code check. Re-measured on the device the comment names,
  /// every arity and name failure exits 1 — one argument, three arguments and
  /// none — and a quoted space never reaches the usage path at all.
  ///
  /// A repo that requires unverified behaviour to be labelled unverified cannot
  /// carry a "captured verbatim" transcript that was not. This is the guard
  /// that keeps the claim from coming back.
  #[test]
  fn nothing_here_claims_setprop_can_fail_with_a_zero_exit() {
    // Only the code above this test module: the assertion below quotes the
    // very claims it forbids, so scanning the whole file would match itself.
    let production = include_str!("props.rs")
      .split("\n#[cfg(test)]\nmod tests")
      .next()
      .expect("the file has a body");
    for claim in ["EXIT STATUS 0", "exits 0", "exits zero", "zero exit status"] {
      assert!(
        !production.contains(claim),
        "{claim:?}: every setprop refusal measured on API 36 exits 1"
      );
    }
  }

  #[test]
  fn an_unrecognised_message_is_kept_verbatim_rather_than_guessed_at() {
    assert_eq!(
      parse_setprop_failure("something nobody has seen before\nsecond line"),
      Some(SetpropRefusal::Other(
        "something nobody has seen before".to_string()
      ))
    );
  }

  // -- explanations -------------------------------------------------------

  /// Android's message says "92 bytes vs a max of 92" because its limit counts
  /// the NUL. Repeating that to a user is confusing, so the explanation gives
  /// the number they can actually type.
  #[test]
  fn the_too_long_explanation_gives_the_usable_limit_not_the_platform_constant() {
    let text = explain_refusal("debug.x", &SetpropRefusal::TooLong { bytes: 92, max: 92 });
    assert!(text.contains("91"), "{text}");
    assert!(text.contains("92"), "{text}");
  }

  #[test]
  fn the_denied_explanation_lists_what_can_be_written_instead() {
    let text = explain_refusal(
      "persist.sys.locale",
      &SetpropRefusal::Denied {
        name: "persist.sys.locale".to_string(),
      },
    );
    assert!(text.contains("persist.sys.locale"), "{text}");
    for prefix in SHELL_WRITABLE_PREFIXES {
      assert!(text.contains(prefix), "{prefix} missing from: {text}");
    }
  }

  #[test]
  fn the_usage_explanation_says_nothing_changed() {
    let text = explain_refusal("debug.x", &SetpropRefusal::Usage);
    assert!(text.contains("Nothing was changed"), "{text}");
  }

  #[test]
  fn the_invalid_character_explanation_quotes_the_device() {
    let text = explain_refusal(
      "debug.x!",
      &SetpropRefusal::InvalidCharacter {
        character: "!".to_string(),
        name: "debug.x!".to_string(),
      },
    );
    assert!(text.contains('!'), "{text}");
  }

  #[test]
  fn an_unknown_refusal_still_shows_the_device_text() {
    let text = explain_refusal("debug.x", &SetpropRefusal::Other("weird".to_string()));
    assert!(text.contains("weird"), "{text}");
  }

  #[test]
  fn a_snapshot_serialises_as_camel_case_for_the_frontend() {
    let json = serde_json::to_string(&filter_properties(
      &props(&[("debug.x", "1")]),
      "",
      PropertyFilter::All,
    ))
    .expect("serialize");
    assert!(json.contains("\"writability\":\"settable\""), "{json}");
    assert!(json.contains("\"truncated\":false"), "{json}");
  }
}
