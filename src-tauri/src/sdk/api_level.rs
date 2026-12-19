//! Android API level, in every form Google actually publishes.
//!
//! The SDK repository does not restrict the `android-…` segment of a package
//! path to an integer. Live on 2026-08-29 the repository serves all of:
//!
//! ```text
//! android-34            plain integer
//! android-36.1          dotted minor release
//! android-37.2-beta1    dotted release with a preview qualifier
//! android-35-ext15      SDK extension level on top of a base API
//! android-CANARY        codename, no number at all
//! ```
//!
//! Parsing that segment as `u8` silently dropped every non-integer directory,
//! which hid the four newest Android releases from the image list *and* made an
//! installed image with such a name invisible on the next scan.
//!
//! # Wire format
//!
//! [`ApiLevel`] serialises as a JSON **number** when it is a plain integer and
//! as a **string** otherwise, and deserialises from either. A stored
//! `"api_level": 34` therefore round-trips unchanged, which keeps the payload
//! compatible with the `Device` record (whose `api_level` is a plain integer).

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

/// The `android-` prefix every API directory and package segment carries.
const DIR_PREFIX: &str = "android-";

/// An Android API level parsed from a package path or an on-disk directory.
///
/// Ordering is "newest last": codenames outrank every numbered release, a
/// preview qualifier sorts below the same release without one, and an SDK
/// extension sorts above its own base level.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ApiLevel {
  /// Canonical text, exactly the segment after `android-`.
  text: String,
  /// Base API number. `None` only for a pure codename such as `CANARY`.
  major: Option<u32>,
  /// Dotted minor, as in `36.1`. `None` when undotted, and `Some(0)` for
  /// `37.0` — upstream ships `android-37` and `android-37.0` as *different*
  /// directories, so the trailing `.0` has to survive a round-trip.
  minor: Option<u32>,
  /// SDK extension level, as in `35-ext15`. Zero when absent.
  extension: u32,
  /// Preview qualifier, as in `37.2-beta1`. `None` means a final release.
  qualifier: Option<String>,
}

/// Split a trailing run of digits off a qualifier so `beta10` sorts after
/// `beta2` instead of before it.
fn split_trailing_number(value: &str) -> (&str, u32) {
  let digits_start = value
    .rfind(|c: char| !c.is_ascii_digit())
    .map_or(0, |i| i + c_len(value, i));
  let (word, number) = value.split_at(digits_start);
  (word, number.parse().unwrap_or(0))
}

/// Byte length of the character starting at `index`. Qualifiers are ASCII in
/// practice, but a stray multi-byte char must not panic the split above.
fn c_len(value: &str, index: usize) -> usize {
  value[index..].chars().next().map_or(1, |c| c.len_utf8())
}

impl ApiLevel {
  /// Build a plain integer level.
  pub fn from_number(level: u32) -> Self {
    Self {
      text: level.to_string(),
      major: Some(level),
      minor: None,
      extension: 0,
      qualifier: None,
    }
  }

  /// Parse the segment that follows `android-`, e.g. `36.1` or `35-ext15`.
  ///
  /// Returns `None` only for an empty segment. Anything non-numeric is kept
  /// verbatim as a codename rather than dropped, so an unfamiliar future
  /// directory still shows up in the UI.
  pub fn parse(segment: &str) -> Option<Self> {
    let segment = segment.trim();
    if segment.is_empty() {
      return None;
    }

    // `35-ext15` -> base `35`, extension 15.
    if let Some((base, ext)) = segment.rsplit_once("-ext")
      && !base.is_empty()
      && !ext.is_empty()
      && ext.bytes().all(|b| b.is_ascii_digit())
      && let Some((major, minor)) = parse_dotted(base)
    {
      let extension: u32 = ext.parse().ok()?;
      return Some(Self {
        text: render(major, minor, extension, None),
        major: Some(major),
        minor,
        extension,
        qualifier: None,
      });
    }

    // `37.2-beta1` -> base `37.2`, qualifier `beta1`.
    if let Some((base, qualifier)) = segment.split_once('-')
      && !base.is_empty()
      && !qualifier.is_empty()
      && let Some((major, minor)) = parse_dotted(base)
    {
      return Some(Self {
        text: render(major, minor, 0, Some(qualifier)),
        major: Some(major),
        minor,
        extension: 0,
        qualifier: Some(qualifier.to_string()),
      });
    }

    // `34`, `36.1` or `37.0`.
    if let Some((major, minor)) = parse_dotted(segment) {
      return Some(Self {
        text: render(major, minor, 0, None),
        major: Some(major),
        minor,
        extension: 0,
        qualifier: None,
      });
    }

    // `CANARY`, or anything else Google invents next.
    Some(Self {
      text: segment.to_string(),
      major: None,
      minor: None,
      extension: 0,
      qualifier: None,
    })
  }

  /// Parse a directory or package segment including its `android-` prefix.
  pub fn from_dir_name(name: &str) -> Option<Self> {
    Self::parse(name.trim().strip_prefix(DIR_PREFIX)?)
  }

  /// The directory name this level lives under, e.g. `android-36.1`.
  pub fn dir_name(&self) -> String {
    format!("{DIR_PREFIX}{}", self.text)
  }

  /// Canonical segment text without the `android-` prefix.
  pub fn as_str(&self) -> &str {
    &self.text
  }

  /// Base API number, or `None` for a pure codename.
  pub fn major(&self) -> Option<u32> {
    self.major
  }

  /// Base API number narrowed to `u16` for records that store a plain integer
  /// (the `Device` row, AVD config). `None` for a codename, and for the
  /// implausible case of a number past `u16`.
  pub fn major_u16(&self) -> Option<u16> {
    self.major().and_then(|m| u16::try_from(m).ok())
  }

  /// True when this level is exactly an integer, so it serialises as a JSON
  /// number and can be stored anywhere an integer API level is expected.
  pub fn is_plain_integer(&self) -> bool {
    self.major.is_some() && self.minor.is_none() && self.extension == 0 && self.qualifier.is_none()
  }

  /// True for a preview/beta or codename release, which should not be offered
  /// as a default.
  pub fn is_preview(&self) -> bool {
    self.major.is_none() || self.qualifier.is_some()
  }

  /// SDK extension level, zero when this is not an extension directory.
  pub fn extension(&self) -> u32 {
    self.extension
  }

  /// Tuple used for both `Ord` and dedup. Codenames sort above every number;
  /// a qualifier sorts below the same release without one.
  fn sort_key(&self) -> (bool, u32, u32, u32, bool, (&str, u32)) {
    let qualifier = self
      .qualifier
      .as_deref()
      .map_or(("", 0), split_trailing_number);
    (
      self.major.is_none(),
      self.major.unwrap_or(0),
      self.minor.unwrap_or(0),
      self.extension,
      self.qualifier.is_none(),
      qualifier,
    )
  }
}

/// Render the canonical text form, so `parse` round-trips through `Display`.
///
/// `minor` is `Option` rather than a plain number precisely so `37.0` renders
/// back as `37.0` and not as `37`.
fn render(major: u32, minor: Option<u32>, extension: u32, qualifier: Option<&str>) -> String {
  let mut text = major.to_string();
  if let Some(minor) = minor {
    text.push('.');
    text.push_str(&minor.to_string());
  }
  if extension > 0 {
    text.push_str("-ext");
    text.push_str(&extension.to_string());
  }
  if let Some(q) = qualifier {
    text.push('-');
    text.push_str(q);
  }
  text
}

/// Parse `34`, `36.1` or `37.0` into `(major, minor)`. `None` when either half
/// is not a plain decimal number.
fn parse_dotted(value: &str) -> Option<(u32, Option<u32>)> {
  match value.split_once('.') {
    None => Some((parse_decimal(value)?, None)),
    Some((major, minor)) => Some((parse_decimal(major)?, Some(parse_decimal(minor)?))),
  }
}

fn parse_decimal(value: &str) -> Option<u32> {
  if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
    return None;
  }
  value.parse().ok()
}

impl fmt::Display for ApiLevel {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.text)
  }
}

impl FromStr for ApiLevel {
  type Err = String;

  fn from_str(value: &str) -> Result<Self, Self::Err> {
    Self::parse(value).ok_or_else(|| "empty api level".to_string())
  }
}

impl From<u32> for ApiLevel {
  fn from(level: u32) -> Self {
    Self::from_number(level)
  }
}

impl Ord for ApiLevel {
  fn cmp(&self, other: &Self) -> Ordering {
    self
      .sort_key()
      .cmp(&other.sort_key())
      // Two different codenames share a sort key prefix; fall back to the text
      // so ordering stays total and stable.
      .then_with(|| self.text.cmp(&other.text))
  }
}

impl PartialOrd for ApiLevel {
  fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
    Some(self.cmp(other))
  }
}

impl Serialize for ApiLevel {
  /// A plain integer level stays a JSON number so existing consumers (and the
  /// `Device` record) keep working; every richer form becomes a string.
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    match (self.is_plain_integer(), self.major) {
      (true, Some(major)) => serializer.serialize_u32(major),
      _ => serializer.serialize_str(&self.text),
    }
  }
}

impl<'de> Deserialize<'de> for ApiLevel {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    struct ApiLevelVisitor;

    impl Visitor<'_> for ApiLevelVisitor {
      type Value = ApiLevel;

      fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an API level as an integer (34) or a string (\"36.1\")")
      }

      fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
        let level = u32::try_from(value).map_err(|_| E::custom("api level out of range"))?;
        Ok(ApiLevel::from_number(level))
      }

      fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
        let level = u32::try_from(value).map_err(|_| E::custom("api level out of range"))?;
        Ok(ApiLevel::from_number(level))
      }

      fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
        // Accept both `34` and `android-34` so a stored package segment
        // deserialises without pre-stripping.
        let segment = value.strip_prefix(DIR_PREFIX).unwrap_or(value);
        ApiLevel::parse(segment).ok_or_else(|| E::custom("empty api level"))
      }
    }

    deserializer.deserialize_any(ApiLevelVisitor)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// Every `android-*` directory the live repository served on 2026-08-29,
  /// gathered from all eleven sys-img manifests plus repository2-3.xml.
  const REAL_DIRECTORY_NAMES: &[&str] = &[
    "android-10",
    "android-14",
    "android-15",
    "android-16",
    "android-17",
    "android-18",
    "android-19",
    "android-21",
    "android-22",
    "android-23",
    "android-24",
    "android-25",
    "android-26",
    "android-27",
    "android-28",
    "android-29",
    "android-30",
    "android-31",
    "android-32",
    "android-33",
    "android-33-ext4",
    "android-33-ext5",
    "android-34",
    "android-34-ext8",
    "android-34-ext9",
    "android-34-ext10",
    "android-34-ext11",
    "android-34-ext12",
    "android-35",
    "android-35-ext14",
    "android-35-ext15",
    "android-36",
    "android-36-ext18",
    "android-36-ext19",
    "android-36.1",
    "android-37.0",
    "android-37.1",
    "android-37.2-beta1",
    "android-37.2-beta2",
    "android-37.2-beta3",
    "android-CANARY",
  ];

  fn lvl(segment: &str) -> ApiLevel {
    ApiLevel::parse(segment).expect("parses")
  }

  #[test]
  fn every_real_directory_name_parses() {
    for name in REAL_DIRECTORY_NAMES {
      assert!(
        ApiLevel::from_dir_name(name).is_some(),
        "{name} failed to parse"
      );
    }
  }

  #[test]
  fn every_real_directory_name_round_trips() {
    for name in REAL_DIRECTORY_NAMES {
      let parsed = ApiLevel::from_dir_name(name).expect("parses");
      assert_eq!(
        parsed.dir_name(),
        *name,
        "{name} did not round-trip (got {})",
        parsed.dir_name()
      );
    }
  }

  #[test]
  fn plain_integer_form() {
    let a = lvl("34");
    assert_eq!(a.major(), Some(34));
    assert_eq!(a.major_u16(), Some(34));
    assert_eq!(a.extension(), 0);
    assert!(a.is_plain_integer());
    assert!(!a.is_preview());
    assert_eq!(a.to_string(), "34");
    assert_eq!(a.dir_name(), "android-34");
  }

  #[test]
  fn dotted_form_is_not_an_integer() {
    let a = lvl("36.1");
    assert_eq!(a.major(), Some(36));
    assert!(!a.is_plain_integer());
    assert!(!a.is_preview());
    assert_eq!(a.to_string(), "36.1");
  }

  #[test]
  fn dotted_zero_minor_is_preserved_verbatim() {
    // `android-37.0` and `android-37` are different directories upstream, so
    // the `.0` must survive parse -> Display.
    let a = lvl("37.0");
    assert_eq!(a.to_string(), "37.0");
    assert_eq!(a.dir_name(), "android-37.0");
    assert_ne!(a, lvl("37"));
  }

  #[test]
  fn extension_form() {
    let a = lvl("35-ext15");
    assert_eq!(a.major(), Some(35));
    assert_eq!(a.extension(), 15);
    assert!(!a.is_plain_integer());
    assert!(!a.is_preview());
    assert_eq!(a.to_string(), "35-ext15");
  }

  #[test]
  fn preview_qualifier_form() {
    let a = lvl("37.2-beta1");
    assert_eq!(a.major(), Some(37));
    assert!(a.is_preview());
    assert!(!a.is_plain_integer());
    assert_eq!(a.to_string(), "37.2-beta1");
  }

  #[test]
  fn codename_form() {
    let a = lvl("CANARY");
    assert_eq!(a.major(), None);
    assert_eq!(a.major_u16(), None);
    assert!(a.is_preview());
    assert!(!a.is_plain_integer());
    assert_eq!(a.dir_name(), "android-CANARY");
  }

  #[test]
  fn empty_segment_is_rejected() {
    assert!(ApiLevel::parse("").is_none());
    assert!(ApiLevel::parse("   ").is_none());
    assert!(ApiLevel::from_dir_name("android-").is_none());
  }

  #[test]
  fn from_dir_name_requires_the_prefix() {
    assert!(ApiLevel::from_dir_name("34").is_none());
    assert!(ApiLevel::from_dir_name("platforms").is_none());
    assert!(ApiLevel::from_dir_name("android-34").is_some());
  }

  #[test]
  fn ordering_is_newest_last() {
    let mut levels: Vec<ApiLevel> = [
      "CANARY",
      "34",
      "37.2-beta1",
      "35-ext15",
      "36.1",
      "35",
      "37.0",
      "36",
    ]
    .iter()
    .map(|s| lvl(s))
    .collect();
    levels.sort();
    let ordered: Vec<String> = levels.iter().map(ToString::to_string).collect();
    assert_eq!(
      ordered,
      vec![
        "34",
        "35",
        "35-ext15",
        "36",
        "36.1",
        "37.0",
        "37.2-beta1",
        "CANARY"
      ]
    );
  }

  #[test]
  fn extension_outranks_its_base_level() {
    assert!(lvl("35-ext15") > lvl("35"));
    assert!(lvl("35-ext15") > lvl("35-ext14"));
    // ...but never reaches the next base level.
    assert!(lvl("35-ext15") < lvl("36"));
  }

  #[test]
  fn preview_sorts_below_the_same_final_release() {
    assert!(lvl("37.2-beta1") < lvl("37.2"));
    assert!(lvl("37.2-beta1") < lvl("37.2-beta2"));
  }

  #[test]
  fn numeric_qualifier_sorts_numerically_not_lexically() {
    assert!(lvl("37.2-beta2") < lvl("37.2-beta10"));
  }

  #[test]
  fn codenames_outrank_every_number() {
    assert!(lvl("CANARY") > lvl("37.1"));
    assert!(lvl("CANARY") > lvl("999"));
  }

  #[test]
  fn ordering_is_total_over_the_real_directory_set() {
    let mut levels: Vec<ApiLevel> = REAL_DIRECTORY_NAMES
      .iter()
      .map(|n| ApiLevel::from_dir_name(n).expect("parses"))
      .collect();
    levels.sort();
    // A total order with no equal-but-distinct pairs: sorting then deduping
    // must not lose anything, because every directory name is distinct.
    let before = levels.len();
    levels.dedup();
    assert_eq!(levels.len(), before);
    assert_eq!(levels.last().expect("non-empty").to_string(), "CANARY");
    assert_eq!(levels.first().expect("non-empty").to_string(), "10");
  }

  #[test]
  fn serialises_plain_integers_as_json_numbers() {
    assert_eq!(serde_json::to_string(&lvl("34")).expect("json"), "34");
    assert_eq!(
      serde_json::to_string(&ApiLevel::from_number(21)).expect("json"),
      "21"
    );
  }

  #[test]
  fn serialises_richer_forms_as_json_strings() {
    assert_eq!(
      serde_json::to_string(&lvl("36.1")).expect("json"),
      "\"36.1\""
    );
    assert_eq!(
      serde_json::to_string(&lvl("35-ext15")).expect("json"),
      "\"35-ext15\""
    );
    assert_eq!(
      serde_json::to_string(&lvl("CANARY")).expect("json"),
      "\"CANARY\""
    );
  }

  #[test]
  fn deserialises_a_plain_integer_for_wire_compatibility() {
    // The stored `Device.api_level` and every existing payload is a bare
    // integer; widening that field must not break this.
    let parsed: ApiLevel = serde_json::from_str("34").expect("int");
    assert_eq!(parsed, ApiLevel::from_number(34));
    assert!(parsed.is_plain_integer());
  }

  #[test]
  fn deserialises_strings_with_and_without_the_prefix() {
    let a: ApiLevel = serde_json::from_str("\"36.1\"").expect("str");
    assert_eq!(a.to_string(), "36.1");
    let b: ApiLevel = serde_json::from_str("\"android-35-ext15\"").expect("str");
    assert_eq!(b.to_string(), "35-ext15");
  }

  #[test]
  fn serde_round_trips_every_real_directory_name() {
    for name in REAL_DIRECTORY_NAMES {
      let parsed = ApiLevel::from_dir_name(name).expect("parses");
      let json = serde_json::to_string(&parsed).expect("json");
      let back: ApiLevel = serde_json::from_str(&json).expect("back");
      assert_eq!(back, parsed, "{name} lost fidelity through {json}");
    }
  }

  #[test]
  fn deserialise_rejects_an_empty_string() {
    assert!(serde_json::from_str::<ApiLevel>("\"\"").is_err());
  }

  #[test]
  fn from_str_matches_parse() {
    assert_eq!("36.1".parse::<ApiLevel>().expect("ok"), lvl("36.1"));
    assert!("".parse::<ApiLevel>().is_err());
  }

  #[test]
  fn split_trailing_number_handles_edges() {
    assert_eq!(split_trailing_number("beta1"), ("beta", 1));
    assert_eq!(split_trailing_number("beta10"), ("beta", 10));
    assert_eq!(split_trailing_number("rc"), ("rc", 0));
    assert_eq!(split_trailing_number("12"), ("", 12));
    assert_eq!(split_trailing_number(""), ("", 0));
  }

  #[test]
  fn malformed_extension_falls_back_to_a_literal() {
    // `-ext` with no digits is not an extension; keep the text intact rather
    // than dropping the directory.
    let a = lvl("35-ext");
    assert_eq!(a.to_string(), "35-ext");
    assert_eq!(a.major(), Some(35));
    assert!(a.is_preview(), "an unparsed suffix is treated as a preview");
  }

  #[test]
  fn wholly_unknown_segment_survives_as_a_codename() {
    let a = lvl("VANILLA_ICE_CREAM");
    assert_eq!(a.dir_name(), "android-VANILLA_ICE_CREAM");
    assert_eq!(a.major(), None);
  }
}
