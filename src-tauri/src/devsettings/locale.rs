//! Locale, language, country and timezone: the device's regional settings.
//!
//! # Locale is harder than every recipe admits
//!
//! The three routes usually suggested were each tested on this machine against
//! a live Pixel_9a (API 36, `google_apis_playstore/arm64-v8a`). Two of the
//! three do not do what they are advertised to do:
//!
//! **`cmd locale` — real, but per-app only.** It is the shell interface to
//! `android.app.ILocaleManager`, and on API 36 its entire command set is:
//!
//! ```text
//! $ adb -s emulator-5554 shell cmd locale help
//! Locale manager (locale) shell commands:
//!   help
//!   set-app-locales <PACKAGE_NAME> [--user <USER_ID>] [--locales <LOCALE_INFO>][--delegate <FROM_DELEGATE>]
//!   get-app-locales <PACKAGE_NAME> [--user <USER_ID>]
//!   set-app-localeconfig <PACKAGE_NAME> [--user <USER_ID>] [--locales <LOCALE_INFO>]
//!   get-app-localeconfig <PACKAGE_NAME> [--user <USER_ID>]
//! ```
//!
//! There is **no system-wide setter in it at all**. Every command takes a
//! package name. It does work, verified as an unprivileged round trip:
//!
//! ```text
//! $ adb shell cmd locale get-app-locales com.android.settings
//! Locales for com.android.settings for user 0 are []
//! $ adb shell cmd locale set-app-locales com.android.settings --locales fr-FR
//! $ adb shell cmd locale get-app-locales com.android.settings
//! Locales for com.android.settings for user 0 are [fr-FR]
//! ```
//!
//! **`setprop persist.sys.locale` — refused without root.** Measured:
//!
//! ```text
//! $ adb -s emulator-5554 shell setprop persist.sys.locale en-US
//! Failed to set property 'persist.sys.locale' to 'en-US'.
//! See dmesg for error reason.                                   ← exit 1
//! ```
//!
//! And on a `google_apis_playstore` image root is permanently unavailable, so
//! on the images this app installs by default that route does not exist.
//!
//! **`am broadcast` — needs a helper app.** The commonly-cited
//! `com.android.intent.action.SET_LOCALE` broadcast is handled by a third-party
//! *ADB Change Language* APK, not by the framework. With no such package
//! installed the broadcast goes nowhere and `am` still exits 0. It is not
//! implemented here; installing an APK to change a setting is not something
//! this app should do behind the user's back.
//!
//! **What does work for the whole system: the launch flag.** From this SDK's
//! `emulator -help-all` (36.2.12.0), quoted exactly:
//!
//! ```text
//! -change-locale <locale>     use this locale instead of the current one. Restarts the framework.
//! -change-language <language> use this language instead of the current one. Restarts the framework.
//! -change-country <country>   use this country instead of the current one. Restarts the framework.
//! ```
//!
//! and `emulator -help-change-locale` in full:
//!
//! ```text
//!   Change the device's locale to the locale code specified.
//!   The emulator will cold boot and then restart the framework again for
//!   the setting to take effect.
//!   Note that when doing so, the Quickboot snapshot will be overwritten
//!   unless -no-snapshot-save is also issued.
//! ```
//!
//! So the system locale is a **restart-scoped** setting here, and this module
//! says so rather than offering a control that appears to work live. The
//! Quickboot caveat costs nothing in this app: `emulator.rs` already passes
//! `-no-snapshot-save` on every launch.
//!
//! # Timezone is the opposite: it works live, and lies when it fails
//!
//! `cmd alarm set-timezone` is the shell interface to `AlarmManagerService`:
//!
//! ```text
//! $ adb -s emulator-5554 shell cmd alarm help
//!   set-timezone TZ
//!     Set the system timezone to TZ where TZ is an Olson id.
//! ```
//!
//! It works as the unprivileged shell user, which `setprop persist.sys.timezone`
//! does not:
//!
//! ```text
//! $ adb shell cmd alarm set-timezone Europe/Berlin      ← exit 0
//! $ adb shell getprop persist.sys.timezone
//! Europe/Berlin
//! $ adb shell date
//! Sat Aug 29 03:31:02 CEST 2026
//! ```
//!
//! And here is the trap this whole module is shaped around:
//!
//! ```text
//! $ adb shell cmd alarm set-timezone Not/AZone          ← exit 0, NO OUTPUT
//! $ adb shell getprop persist.sys.timezone
//! Europe/Berlin                                          ← unchanged
//! ```
//!
//! A bogus zone is accepted, discarded, and reported as a success. So
//! [`set_timezone`] validates the string against the zoneinfo form first, and
//! then **reads `persist.sys.timezone` back and compares**. Nothing here trusts
//! the exit code.

use super::{Probe, SettingsError, SettingsResult};
use crate::adb::serial::Serial;
use crate::adb::shell::{self, Quoting};
use crate::adb::{Adb, SHELL_TIMEOUT};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// Property holding the locale a user (or `-change-locale`) chose.
pub const PROP_PERSIST_LOCALE: &str = "persist.sys.locale";
/// Property holding the locale baked into the system image.
pub const PROP_PRODUCT_LOCALE: &str = "ro.product.locale";
/// Property holding the current timezone. Written by `cmd alarm set-timezone`.
pub const PROP_TIMEZONE: &str = "persist.sys.timezone";

/// Longest value either validator will look at, so a pasted file cannot become
/// a multi-megabyte argv entry.
const MAX_VALUE_LEN: usize = 120;

// ---------------------------------------------------------------------------
// BCP-47 language tags
// ---------------------------------------------------------------------------

/// A well-formed BCP-47 language tag, in canonical case.
///
/// Only the subset Android actually consumes is modelled: language, an
/// optional script, an optional region, and any variants kept verbatim.
/// Extensions and private-use subtags are refused rather than half-supported —
/// nothing in this app has a use for `en-US-u-ca-buddhist`, and accepting a
/// shape we do not canonicalise correctly is how a launch flag ends up
/// carrying something the emulator quietly ignores.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanguageTag {
  /// ISO 639 language, lowercase. Always present.
  pub language: String,
  /// ISO 15924 script in title case (`Latn`, `Hans`), when given.
  pub script: Option<String>,
  /// ISO 3166-1 alpha-2 uppercase, or a UN M.49 three-digit code, when given.
  pub region: Option<String>,
  /// Variant subtags, lowercased, in the order written.
  pub variants: Vec<String>,
}

impl LanguageTag {
  /// The canonical tag, hyphen separated: `fr-FR`, `zh-Hans-CN`.
  pub fn to_bcp47(&self) -> String {
    let mut out = self.language.clone();
    if let Some(script) = &self.script {
      out.push('-');
      out.push_str(script);
    }
    if let Some(region) = &self.region {
      out.push('-');
      out.push_str(region);
    }
    for variant in &self.variants {
      out.push('-');
      out.push_str(variant);
    }
    out
  }

  /// The language alone, for `-change-language`.
  pub fn language_code(&self) -> &str {
    &self.language
  }

  /// The region alone, for `-change-country`. `None` for a tag with no region.
  pub fn region_code(&self) -> Option<&str> {
    self.region.as_deref()
  }

  /// The launch flag that matches this tag's shape. Pure.
  ///
  /// The emulator ships three separate flags, all verified present in
  /// `emulator -help-all` (36.2.12.0):
  ///
  /// ```text
  /// -change-locale <locale>     use this locale instead of the current one. Restarts the framework.
  /// -change-language <language> use this language instead of the current one. Restarts the framework.
  /// -change-country <country>   use this country instead of the current one. Restarts the framework.
  /// ```
  ///
  /// A tag with a region is a locale and gets `-change-locale`. A bare
  /// language is not a locale, and `-change-language` is the flag the emulator
  /// provides for exactly that case — using `-change-locale fr` instead would
  /// be passing a shape the flag was not documented to take, which is the kind
  /// of guess that ends in a silent no-op.
  pub fn launch_flag(&self) -> Vec<String> {
    if self.region_code().is_some() {
      vec!["-change-locale".to_string(), self.to_bcp47()]
    } else {
      vec![
        "-change-language".to_string(),
        self.language_code().to_string(),
      ]
    }
  }
}

impl fmt::Display for LanguageTag {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.to_bcp47())
  }
}

/// Validate and canonicalise a BCP-47 language tag. Pure.
///
/// `_` is accepted as a separator as well as `-`. Android has used both
/// spellings across its history — `en_US` in older `persist.sys.locale` values
/// and in `ro.product.locale` on some images, `en-US` in current ones — and a
/// validator that refuses the underscore form rejects values it read off the
/// device itself. The output is always hyphenated.
pub fn validate_language_tag(text: &str) -> Result<LanguageTag, SettingsError> {
  let trimmed = text.trim();
  let invalid = |reason: &str| SettingsError::Invalid {
    field: "locale",
    value: trimmed.chars().take(MAX_VALUE_LEN).collect(),
    reason: reason.to_string(),
  };

  if trimmed.is_empty() {
    return Err(invalid("a locale cannot be empty"));
  }
  if trimmed.len() > MAX_VALUE_LEN {
    return Err(invalid(&format!(
      "longer than {MAX_VALUE_LEN} characters, which no language tag is"
    )));
  }
  if !trimmed.is_ascii() {
    return Err(invalid(
      "language tags are ASCII; write the tag (ja-JP), not the language's own name",
    ));
  }

  let parts: Vec<&str> = trimmed.split(['-', '_']).collect();
  if parts.iter().any(|part| part.is_empty()) {
    return Err(invalid(
      "it has an empty section; write it as language-REGION, e.g. fr-FR",
    ));
  }

  let mut parts = parts.into_iter();
  // Unwrap-free: `split` on a non-empty string always yields at least one item.
  let language_raw = parts.next().unwrap_or_default();
  if !(2..=8).contains(&language_raw.len())
    || !language_raw.chars().all(|c| c.is_ascii_alphabetic())
  {
    return Err(invalid(
      "it must start with a 2- or 3-letter language code, e.g. fr, en, ja",
    ));
  }
  let language = language_raw.to_ascii_lowercase();

  let mut script = None;
  let mut region = None;
  let mut variants = Vec::new();

  for part in parts {
    let alpha = part.chars().all(|c| c.is_ascii_alphabetic());
    let digits = part.chars().all(|c| c.is_ascii_digit());
    let alnum = part.chars().all(|c| c.is_ascii_alphanumeric());

    if script.is_none() && region.is_none() && variants.is_empty() && part.len() == 4 && alpha {
      script = Some(title_case(part));
    } else if region.is_none()
      && variants.is_empty()
      && ((part.len() == 2 && alpha) || (part.len() == 3 && digits))
    {
      region = Some(part.to_ascii_uppercase());
    } else if alnum
      && part.len() <= 8
      && ((part.len() == 4 && part.starts_with(|c: char| c.is_ascii_digit()))
        || (part.len() >= 5 && (region.is_some() || !alpha)))
    {
      // BCP-47 variant: 5-8 alphanumerics, or a digit plus three alphanumerics.
      //
      // An *alphabetic* variant is only accepted after a region has been seen.
      // Bare BCP-47 would allow `fr-FRANCE` — `FRANCE` is six letters and so a
      // well-formed variant subtag — but nobody typing that means a variant;
      // they mean the region and have written the country's name instead of
      // its code. The emulator would take `-change-locale fr-FRANCE` and
      // silently ignore it, which is exactly the failure this module exists to
      // prevent, so it is refused here with a message naming the real shape.
      // The real Android variants that matter keep working: `ca-ES-valencia`
      // has its region, and a digit-initial variant like `de-1901` is
      // unambiguous without one.
      variants.push(part.to_ascii_lowercase());
    } else if part.len() == 1 {
      return Err(invalid(
        "extension and private-use subtags (the -u-, -x- forms) are not supported here",
      ));
    } else {
      return Err(invalid(&format!(
        "{part:?} is not a script (4 letters), a region (2 letters or 3 digits) or a variant"
      )));
    }
  }

  Ok(LanguageTag {
    language,
    script,
    region,
    variants,
  })
}

fn title_case(text: &str) -> String {
  let mut chars = text.chars();
  match chars.next() {
    Some(first) => first.to_ascii_uppercase().to_string() + &chars.as_str().to_ascii_lowercase(),
    None => String::new(),
  }
}

/// Compare two locale strings the way a device would. Pure.
///
/// Case-insensitive, and `_` is treated as `-`, because the same locale is
/// spelled `en_US` and `en-US` in different places on the same device. Used to
/// decide whether a restart would actually change anything, so being strict
/// here would mean permanently offering a restart that does nothing.
pub fn locales_match(a: &str, b: &str) -> bool {
  fn normalise(text: &str) -> String {
    text.trim().replace('_', "-").to_ascii_lowercase()
  }
  normalise(a) == normalise(b)
}

// ---------------------------------------------------------------------------
// IANA timezones
// ---------------------------------------------------------------------------

/// Abbreviations people reach for that the zoneinfo database does not accept as
/// a zone name, called out because `emulator -help-timezone` singles them out:
///
/// > using a human-friendly abbreviation like 'PST' or 'CET' will not work, as
/// > well as using values that are not defined by the zoneinfo database.
///
/// This list only decides how *pointed* the refusal is, never whether one
/// happens: anything without a `/` is refused regardless, by the "it needs an
/// area" rule below. So the list does not have to be exhaustive, and it is
/// deliberately not: an abbreviation that names several different zones (`ART`
/// is used for both Argentina and Arabia) would have to guess one of them in
/// the error message, which is a worse answer than the generic one.
const ABBREVIATIONS: &[&str] = &[
  "PST", "PDT", "MST", "MDT", "CST", "CDT", "EST", "EDT", "CET", "CEST", "EET", "EEST", "WET",
  "BST", "JST", "KST", "AEST", "AEDT", "AWST", "ACST", "NZST", "NZDT", "HST", "AKST",
];

/// Single-component zone names that really are in the database.
const BARE_ZONES: &[&str] = &["UTC", "GMT", "Universal", "Zulu"];

/// Validate a timezone against the zoneinfo naming form. Pure.
///
/// This is the gate that stops [`set_timezone`] from sending something
/// `cmd alarm set-timezone` would discard while exiting zero. It checks the
/// *form* — it cannot check that a well-formed name exists in the device's
/// tzdata, which is what the read-back in [`set_timezone`] is for.
///
/// The form, from `emulator -help-timezone`: `Area/Location`, or
/// `Area/SubArea/Location`. Examples the help gives: `America/Los_Angeles`,
/// `Europe/Paris`.
pub fn validate_timezone(text: &str) -> Result<String, SettingsError> {
  let trimmed = text.trim();
  let invalid = |reason: &str| SettingsError::Invalid {
    field: "timezone",
    value: trimmed.chars().take(MAX_VALUE_LEN).collect(),
    reason: reason.to_string(),
  };

  if trimmed.is_empty() {
    return Err(invalid("a timezone cannot be empty"));
  }
  if trimmed.len() > MAX_VALUE_LEN {
    return Err(invalid(&format!(
      "longer than {MAX_VALUE_LEN} characters, which no zoneinfo name is"
    )));
  }
  if !trimmed.is_ascii() {
    return Err(invalid("zoneinfo names are ASCII, e.g. Europe/Paris"));
  }
  if BARE_ZONES
    .iter()
    .any(|zone| zone.eq_ignore_ascii_case(trimmed))
  {
    return Ok(canonical_bare_zone(trimmed));
  }
  if ABBREVIATIONS
    .iter()
    .any(|abbr| abbr.eq_ignore_ascii_case(trimmed))
  {
    return Err(invalid(
      "abbreviations are not zoneinfo names. Use the Area/Location form, e.g. America/Los_Angeles \
       rather than PST",
    ));
  }
  if !trimmed.contains('/') {
    return Err(invalid(
      "it needs an area, e.g. Europe/Paris or America/Los_Angeles",
    ));
  }

  let components: Vec<&str> = trimmed.split('/').collect();
  if components.len() > 3 {
    return Err(invalid(
      "zoneinfo names have at most three parts, e.g. America/Argentina/Ushuaia",
    ));
  }
  for component in &components {
    if component.is_empty() {
      return Err(invalid("it has an empty section between slashes"));
    }
    if *component == "." || *component == ".." {
      return Err(invalid("it must not contain path segments like '..'"));
    }
    if !component.starts_with(|c: char| c.is_ascii_alphabetic()) {
      return Err(invalid(&format!("{component:?} must start with a letter")));
    }
    if !component
      .chars()
      .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+'))
    {
      return Err(invalid(&format!(
        "{component:?} contains a character no zoneinfo name uses"
      )));
    }
  }
  Ok(trimmed.to_string())
}

fn canonical_bare_zone(text: &str) -> String {
  BARE_ZONES
    .iter()
    .find(|zone| zone.eq_ignore_ascii_case(text))
    .map_or_else(|| text.to_string(), |zone| (*zone).to_string())
}

// ---------------------------------------------------------------------------
// Observed state
// ---------------------------------------------------------------------------

/// How the system locale can be changed on this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SystemLocaleRoute {
  /// `-change-locale` on the next launch. Always available, needs a restart.
  LaunchFlag,
  /// `setprop persist.sys.locale` plus a framework restart. Needs root, which
  /// a `google_apis_playstore` image never grants.
  RootProperty,
}

/// The device's locale, as observed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocaleState {
  /// The locale actually in force: `persist.sys.locale` when set, otherwise
  /// the image's `ro.product.locale`.
  pub effective: String,
  /// `persist.sys.locale`, unset on a device that has never been changed.
  pub persist_sys_locale: Option<String>,
  /// `ro.product.locale`, baked into the system image.
  pub product_locale: Option<String>,
  /// Which routes exist here, with the evidence for each.
  pub routes: Vec<Probe>,
  /// The route a system-locale change will actually take.
  pub system_route: SystemLocaleRoute,
}

/// Derive the locale state from a bulk `getprop` map. Pure.
///
/// Takes the already-fetched property map rather than doing its own round
/// trip: one `getprop` powers the locale, the timezone, the property inspector
/// and part of the root state, so the settings screen costs one call and not
/// four.
pub fn locale_state_from_props(props: &BTreeMap<String, String>, is_root: bool) -> LocaleState {
  let persist = non_empty(props.get(PROP_PERSIST_LOCALE));
  let product = non_empty(props.get(PROP_PRODUCT_LOCALE));
  let effective = persist
    .clone()
    .or_else(|| product.clone())
    .unwrap_or_else(|| "unknown".to_string());

  let system_route = if is_root {
    SystemLocaleRoute::RootProperty
  } else {
    SystemLocaleRoute::LaunchFlag
  };

  let routes = vec![
    Probe::new(
      "emulator -change-locale <tag>",
      "available on the next start; the emulator cold boots and restarts the framework",
      true,
    ),
    Probe::new(
      "adb shell cmd locale set-app-locales <package> --locales <tag>",
      "available now, but it changes one app rather than the system",
      true,
    ),
    Probe::new(
      "adb shell setprop persist.sys.locale <tag>",
      if is_root {
        "available: this device is running adbd as root"
      } else {
        "Failed to set property 'persist.sys.locale'. See dmesg for error reason. (needs root)"
      },
      is_root,
    ),
  ];

  LocaleState {
    effective,
    persist_sys_locale: persist,
    product_locale: product,
    routes,
    system_route,
  }
}

/// How the timezone can be changed on this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TimezoneRoute {
  /// `cmd alarm set-timezone`, which works live as the shell user.
  AlarmService,
  /// Only the `-timezone` launch flag. Used when the alarm service is not
  /// reachable, which is not the case on any image tested here.
  LaunchFlagOnly,
}

/// The device's timezone, as observed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimezoneState {
  /// `persist.sys.timezone`. `None` on a device that has never had one set.
  pub current: Option<String>,
  pub route: TimezoneRoute,
}

/// Derive the timezone state from a bulk `getprop` map. Pure.
pub fn timezone_state_from_props(props: &BTreeMap<String, String>) -> TimezoneState {
  TimezoneState {
    current: non_empty(props.get(PROP_TIMEZONE)),
    route: TimezoneRoute::AlarmService,
  }
}

/// `getprop` reports an unset property as an empty value, and "set but blank"
/// is not a locale. Both collapse to `None`.
fn non_empty(value: Option<&String>) -> Option<String> {
  value
    .map(|v| v.trim())
    .filter(|v| !v.is_empty())
    .map(str::to_string)
}

// ---------------------------------------------------------------------------
// Per-app locale
// ---------------------------------------------------------------------------

/// Parse `cmd locale get-app-locales` output. Pure.
///
/// Captured verbatim from the device:
///
/// ```text
/// Locales for com.android.settings for user 0 are []
/// Locales for com.android.settings for user 0 are [fr-FR]
/// ```
///
/// `Some(vec![])` and `None` are different answers and are kept apart: an
/// empty list means "this app follows the system locale", while `None` means
/// the command did not answer in a shape we understand — usually an unknown
/// package — and must not be shown as "no override".
pub fn parse_app_locales(text: &str) -> Option<Vec<String>> {
  let line = text.lines().find(|line| line.contains(" are ["))?;
  let open = line.rfind(" are [")? + " are [".len();
  let close = line.rfind(']')?;
  if close < open {
    return None;
  }
  let inside = &line[open..close];
  if inside.trim().is_empty() {
    return Some(Vec::new());
  }
  Some(
    inside
      .split(',')
      .map(|tag| tag.trim().to_string())
      .filter(|tag| !tag.is_empty())
      .collect(),
  )
}

/// Validate an Android package name. Pure.
///
/// Not a security boundary — [`shell::quote_arg`] already makes any string one
/// argument — but a package name is echoed back in error messages and compared
/// against `get-app-locales` output, and letting a whole command line through
/// as a "package" produces a baffling failure two steps later.
pub fn validate_package(text: &str) -> Result<String, SettingsError> {
  let trimmed = text.trim();
  let invalid = |reason: &str| SettingsError::Invalid {
    field: "package name",
    value: trimmed.chars().take(MAX_VALUE_LEN).collect(),
    reason: reason.to_string(),
  };
  if trimmed.is_empty() {
    return Err(invalid("a package name cannot be empty"));
  }
  if trimmed.len() > 255 {
    return Err(invalid("longer than any Android package name can be"));
  }
  if !trimmed
    .chars()
    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'))
  {
    return Err(invalid(
      "package names contain only letters, digits, dots and underscores",
    ));
  }
  if !trimmed.starts_with(|c: char| c.is_ascii_alphabetic()) {
    return Err(invalid("a package name starts with a letter"));
  }
  Ok(trimmed.to_string())
}

/// Read one app's locale override.
pub async fn get_app_locale(
  adb: &Adb,
  serial: &Serial,
  package: &str,
) -> SettingsResult<Vec<String>> {
  let package = validate_package(package)?;
  let text = shell::run_text(
    adb,
    serial,
    &["cmd", "locale", "get-app-locales", &package],
    SHELL_TIMEOUT,
  )
  .await?;
  parse_app_locales(&text).ok_or_else(|| {
    SettingsError::Tool(format!(
      "Could not read the locale of {package} on {serial}. The device answered: {}",
      first_line(&text)
    ))
  })
}

/// Set one app's locale override, then prove it took.
///
/// `None` clears the override and returns the app to the system locale, which
/// is what `--locales` with an empty value means:
///
/// > Empty locale list is used when unspecified.
pub async fn set_app_locale(
  adb: &Adb,
  serial: &Serial,
  package: &str,
  tag: Option<&str>,
) -> SettingsResult<Vec<String>> {
  let package = validate_package(package)?;
  let wanted = match tag {
    Some(text) => Some(validate_language_tag(text)?.to_bcp47()),
    None => None,
  };

  let args: Vec<String> = vec![
    "cmd".to_string(),
    "locale".to_string(),
    "set-app-locales".to_string(),
    package.clone(),
    "--locales".to_string(),
    wanted.clone().unwrap_or_default(),
  ];
  let captured = shell::run(adb, serial, &args, Quoting::Quoted, SHELL_TIMEOUT).await?;
  if !captured.success() {
    return Err(SettingsError::Tool(format!(
      "Setting the locale of {package} on {serial} failed: {}",
      or_no_output(&captured.combined_text())
    )));
  }

  // Read back. `cmd locale` is quieter than `cmd alarm`, but the whole point
  // of this module is that a zero exit is not evidence.
  let observed = get_app_locale(adb, serial, &package).await?;
  let applied = match &wanted {
    Some(tag) => observed.iter().any(|seen| locales_match(seen, tag)),
    None => observed.is_empty(),
  };
  if applied {
    return Ok(observed);
  }
  Err(SettingsError::NotApplied {
    what: format!("the locale of {package}"),
    requested: wanted.unwrap_or_else(|| "(system default)".to_string()),
    observed: if observed.is_empty() {
      "(system default)".to_string()
    } else {
      observed.join(", ")
    },
    hint: format!(
      "Check that {package} is installed for this user: adb -s {serial} shell pm list packages \
       {package}"
    ),
  })
}

// ---------------------------------------------------------------------------
// Timezone
// ---------------------------------------------------------------------------

/// The global setting that lets the network set the timezone.
pub const SETTING_AUTO_TIME_ZONE: &str = "auto_time_zone";

/// Turn automatic timezone on or off, and prove it took.
///
/// The emulator modem sends the host zone in its time signal. With automatic
/// timezone on, the next signal puts the host zone back over a zone that was
/// set by hand, so a manual zone needs it off.
pub async fn set_automatic_timezone(
  adb: &Adb,
  serial: &Serial,
  automatic: bool,
) -> SettingsResult<()> {
  let wanted = if automatic { "1" } else { "0" };
  let put = [
    "settings".to_string(),
    "put".to_string(),
    "global".to_string(),
    SETTING_AUTO_TIME_ZONE.to_string(),
    wanted.to_string(),
  ];
  let captured = shell::run(adb, serial, &put, Quoting::Quoted, SHELL_TIMEOUT).await?;
  if !captured.success() {
    return Err(SettingsError::Tool(format!(
      "Setting automatic timezone on {serial} failed: {}",
      or_no_output(&captured.combined_text())
    )));
  }
  let observed = shell::run_text(
    adb,
    serial,
    &["settings", "get", "global", SETTING_AUTO_TIME_ZONE],
    SHELL_TIMEOUT,
  )
  .await?;
  if observed.trim() == wanted {
    return Ok(());
  }
  Err(SettingsError::NotApplied {
    what: "automatic timezone".to_string(),
    requested: wanted.to_string(),
    observed: or_no_output(&observed),
    hint: format!(
      "Read it yourself with: adb -s {serial} shell settings get global {SETTING_AUTO_TIME_ZONE}"
    ),
  })
}

/// Set the device timezone now, and prove it took.
///
/// Four steps, and the last is not optional:
///
/// 1. Validate the form, because `cmd alarm set-timezone Not/AZone` exits 0.
/// 2. Turn automatic timezone off, or the next modem time signal sets the
///    host zone again.
/// 3. `cmd alarm set-timezone <tz>`.
/// 4. Re-read `persist.sys.timezone` and compare. A well-formed name that is
///    not in the device's tzdata fails exactly like a malformed one — silently
///    — and this is the only thing that catches it.
pub async fn set_timezone(adb: &Adb, serial: &Serial, timezone: &str) -> SettingsResult<String> {
  let zone = validate_timezone(timezone)?;
  set_automatic_timezone(adb, serial, false).await?;

  let args = vec![
    "cmd".to_string(),
    "alarm".to_string(),
    "set-timezone".to_string(),
    zone.clone(),
  ];
  let captured = shell::run(adb, serial, &args, Quoting::Quoted, SHELL_TIMEOUT).await?;
  if !captured.success() {
    return Err(SettingsError::Tool(format!(
      "Setting the timezone on {serial} failed: {}",
      or_no_output(&captured.combined_text())
    )));
  }

  let observed = shell::getprop(adb, serial, PROP_TIMEZONE)
    .await?
    .unwrap_or_default();
  if observed == zone {
    return Ok(zone);
  }
  Err(SettingsError::NotApplied {
    what: "the timezone".to_string(),
    requested: zone,
    observed: if observed.is_empty() {
      "(unset)".to_string()
    } else {
      observed
    },
    hint: "The device accepts any string here and silently ignores a zone it does not have. Pick \
           an IANA zone that exists in its tzdata, such as Europe/Paris or America/Los_Angeles."
      .to_string(),
  })
}

fn first_line(text: &str) -> String {
  text
    .lines()
    .map(str::trim)
    .find(|line| !line.is_empty())
    .unwrap_or("(no output)")
    .to_string()
}

fn or_no_output(text: &str) -> String {
  if text.trim().is_empty() {
    "(no output)".to_string()
  } else {
    text.trim().to_string()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn tag(text: &str) -> LanguageTag {
    validate_language_tag(text).unwrap_or_else(|e| panic!("{text:?} should be valid: {e}"))
  }

  // -- BCP-47 -------------------------------------------------------------

  #[test]
  fn a_plain_language_and_region_canonicalises() {
    assert_eq!(tag("fr-FR").to_bcp47(), "fr-FR");
    assert_eq!(tag("en-US").to_bcp47(), "en-US");
    assert_eq!(tag("ja-JP").to_bcp47(), "ja-JP");
  }

  /// Case is not the user's problem: the device is asked in canonical form
  /// whatever they typed.
  #[test]
  fn case_is_normalised_in_both_directions() {
    assert_eq!(tag("FR-fr").to_bcp47(), "fr-FR");
    assert_eq!(tag("EN-us").to_bcp47(), "en-US");
    assert_eq!(tag("zh-hans-cn").to_bcp47(), "zh-Hans-CN");
  }

  /// The same locale is spelled `en_US` and `en-US` in different places on one
  /// device, so a validator that refused the underscore would reject values it
  /// had just read off that device.
  #[test]
  fn an_underscore_separator_is_accepted_and_hyphenated() {
    assert_eq!(tag("en_US").to_bcp47(), "en-US");
    assert_eq!(tag("zh_Hans_CN").to_bcp47(), "zh-Hans-CN");
  }

  #[test]
  fn a_bare_language_is_valid() {
    let parsed = tag("fr");
    assert_eq!(parsed.to_bcp47(), "fr");
    assert_eq!(parsed.language_code(), "fr");
    assert_eq!(parsed.region_code(), None);
  }

  #[test]
  fn a_script_is_recognised_and_title_cased() {
    let parsed = tag("zh-Hant-TW");
    assert_eq!(parsed.script.as_deref(), Some("Hant"));
    assert_eq!(parsed.region.as_deref(), Some("TW"));
    assert_eq!(parsed.to_bcp47(), "zh-Hant-TW");
  }

  /// UN M.49 numeric regions are real: `es-419` is Latin American Spanish and
  /// ships on Android.
  #[test]
  fn a_numeric_un_m49_region_is_accepted() {
    let parsed = tag("es-419");
    assert_eq!(parsed.region.as_deref(), Some("419"));
    assert_eq!(parsed.to_bcp47(), "es-419");
  }

  #[test]
  fn a_variant_subtag_survives() {
    assert_eq!(tag("ca-ES-VALENCIA").to_bcp47(), "ca-ES-valencia");
    // Digit-initial variants are unambiguous and need no region before them.
    assert_eq!(tag("de-1901").to_bcp47(), "de-1901");
  }

  /// Bare BCP-47 would accept this: `FRANCE` is six letters, which is a
  /// well-formed variant subtag. Nobody typing it means a variant — they mean
  /// the region and have written the country's name instead of its code — and
  /// `-change-locale fr-FRANCE` would be taken by the emulator and silently
  /// ignored. Caught here instead.
  #[test]
  fn a_country_name_where_a_region_code_belongs_is_refused() {
    for bad in ["fr-FRANCE", "en-ENGLAND", "de-GERMANY"] {
      let error = validate_language_tag(bad).expect_err("must refuse");
      assert!(error.to_string().contains("region"), "{bad} -> {error}");
    }
    // The region-code spellings of the same intent still work.
    assert_eq!(tag("fr-FR").to_bcp47(), "fr-FR");
  }

  #[test]
  fn the_language_and_region_are_available_for_the_split_flags() {
    let parsed = tag("pt-BR");
    assert_eq!(parsed.language_code(), "pt");
    assert_eq!(parsed.region_code(), Some("BR"));
  }

  #[test]
  fn an_empty_or_whitespace_locale_is_refused() {
    for bad in ["", "   ", "\n"] {
      assert!(validate_language_tag(bad).is_err(), "{bad:?}");
    }
  }

  #[test]
  fn a_sentence_is_not_a_locale() {
    let error = validate_language_tag("not a locale").expect_err("must refuse");
    assert!(error.to_string().contains("locale"), "{error}");
  }

  #[test]
  fn a_malformed_tag_is_refused_with_a_reason_naming_the_shape() {
    for bad in ["f", "fr-", "-FR", "fr--FR", "fr-F", "fr-FRANCE"] {
      let error = validate_language_tag(bad).unwrap_err();
      assert!(
        matches!(
          error,
          SettingsError::Invalid {
            field: "locale",
            ..
          }
        ),
        "{bad:?} -> {error:?}"
      );
    }
  }

  /// The user's own language name is the most natural wrong answer, so the
  /// message has to point at the tag rather than just saying "invalid".
  #[test]
  fn a_non_ascii_value_is_refused_with_a_pointed_message() {
    let error = validate_language_tag("日本語").expect_err("must refuse");
    assert!(error.to_string().contains("ja-JP"), "{error}");
  }

  #[test]
  fn extension_subtags_are_refused_rather_than_half_supported() {
    let error = validate_language_tag("en-US-u-ca-buddhist").expect_err("must refuse");
    assert!(error.to_string().contains("not supported"), "{error}");
  }

  #[test]
  fn an_absurdly_long_value_is_refused_before_it_reaches_argv() {
    let error = validate_language_tag(&"a".repeat(MAX_VALUE_LEN + 10)).expect_err("too long");
    let SettingsError::Invalid { value, .. } = error else {
      panic!("expected Invalid");
    };
    assert!(
      value.len() <= MAX_VALUE_LEN,
      "the message must not echo the whole thing"
    );
  }

  #[test]
  fn locales_match_across_case_and_separator() {
    assert!(locales_match("en-US", "en_US"));
    assert!(locales_match("EN-us", "en-US"));
    assert!(locales_match(" fr-FR ", "fr-fr"));
    assert!(!locales_match("en-US", "en-GB"));
    assert!(!locales_match("en", "en-US"));
  }

  // -- timezones ----------------------------------------------------------

  #[test]
  fn the_zones_the_emulator_help_gives_as_examples_are_accepted() {
    for zone in ["America/Los_Angeles", "Europe/Paris"] {
      assert_eq!(validate_timezone(zone).expect("valid"), zone);
    }
  }

  #[test]
  fn real_zones_from_this_machine_and_the_device_are_accepted() {
    for zone in [
      "Asia/Yerevan",
      "Europe/Berlin",
      "Asia/Tokyo",
      "America/Argentina/Ushuaia",
      "America/Port-au-Prince",
      "Etc/GMT+5",
      "Pacific/Chatham",
    ] {
      assert_eq!(validate_timezone(zone).expect("valid"), zone);
    }
  }

  #[test]
  fn utc_and_gmt_are_accepted_without_an_area() {
    assert_eq!(validate_timezone("UTC").expect("valid"), "UTC");
    assert_eq!(validate_timezone("utc").expect("valid"), "UTC");
    assert_eq!(validate_timezone("GMT").expect("valid"), "GMT");
  }

  /// `emulator -help-timezone` singles these out, so the message does too.
  #[test]
  fn an_abbreviation_is_refused_with_the_form_to_use_instead() {
    for abbr in ["PST", "CET", "EST", "pst"] {
      let error = validate_timezone(abbr).expect_err("must refuse");
      let message = error.to_string();
      assert!(message.contains("Area/Location"), "{abbr}: {message}");
      assert!(message.contains("America/Los_Angeles"), "{abbr}: {message}");
    }
  }

  #[test]
  fn a_name_with_no_area_is_refused() {
    let error = validate_timezone("Paris").expect_err("must refuse");
    assert!(error.to_string().contains("Europe/Paris"), "{error}");
  }

  /// The abbreviation list only sharpens the message; it is not what does the
  /// refusing. An abbreviation deliberately left out of it — `ART` names two
  /// different zones — must still be rejected, with a usable message.
  #[test]
  fn an_abbreviation_missing_from_the_list_is_still_refused() {
    for abbr in ["ART", "WIB", "ChST", "SAST"] {
      let error = validate_timezone(abbr).expect_err("must refuse");
      assert!(
        error.to_string().contains("Europe/Paris"),
        "{abbr}: {error}"
      );
    }
  }

  #[test]
  fn empty_sections_and_path_traversal_are_refused() {
    for bad in [
      "/Europe/Paris",
      "Europe//Paris",
      "Europe/Paris/",
      "../../etc/passwd",
      "Europe/../Asia/Tokyo",
      "./Europe/Paris",
    ] {
      assert!(validate_timezone(bad).is_err(), "{bad:?} must be refused");
    }
  }

  #[test]
  fn a_component_that_does_not_start_with_a_letter_is_refused() {
    assert!(validate_timezone("123/Paris").is_err());
    assert!(validate_timezone("Europe/9Paris").is_err());
  }

  /// The protocol reaching the device is a shell line, and a newline in a
  /// value is the classic way to smuggle a second command past a quoter.
  #[test]
  fn control_characters_and_shell_metacharacters_never_pass_validation() {
    for bad in [
      "Europe/Paris\nrm -rf /",
      "Europe/Paris; reboot",
      "Europe/$(id)",
      "Europe/Paris`id`",
      "Europe/Paris'",
      "Europe/Par is",
    ] {
      assert!(validate_timezone(bad).is_err(), "{bad:?} must be refused");
    }
    for bad in ["en-US\nrm -rf /", "en;US", "en-US`id`", "en US"] {
      assert!(
        validate_language_tag(bad).is_err(),
        "{bad:?} must be refused"
      );
    }
  }

  #[test]
  fn an_empty_timezone_is_refused() {
    assert!(validate_timezone("").is_err());
    assert!(validate_timezone("   ").is_err());
  }

  #[test]
  fn more_than_three_components_is_refused() {
    assert!(validate_timezone("A/B/C/D").is_err());
  }

  // -- app locale parsing -------------------------------------------------

  /// Both fixtures captured verbatim from the device.
  #[test]
  fn an_empty_override_list_parses_as_an_empty_list_not_as_a_failure() {
    assert_eq!(
      parse_app_locales("Locales for com.android.settings for user 0 are []"),
      Some(Vec::new())
    );
  }

  #[test]
  fn a_single_override_parses() {
    assert_eq!(
      parse_app_locales("Locales for com.android.settings for user 0 are [fr-FR]"),
      Some(vec!["fr-FR".to_string()])
    );
  }

  #[test]
  fn several_overrides_parse_in_order() {
    assert_eq!(
      parse_app_locales("Locales for com.foo for user 0 are [fr-FR,en-GB, ja-JP]"),
      Some(vec![
        "fr-FR".to_string(),
        "en-GB".to_string(),
        "ja-JP".to_string()
      ])
    );
  }

  /// "no override" and "the command did not answer" are different answers, and
  /// showing the second as the first would tell the user their app follows the
  /// system locale when nothing was actually read.
  #[test]
  fn an_unrecognised_answer_is_none_rather_than_an_empty_list() {
    assert_eq!(parse_app_locales(""), None);
    assert_eq!(parse_app_locales("Error: unknown package"), None);
    assert_eq!(parse_app_locales("Locales for com.foo for user 0"), None);
  }

  #[test]
  fn the_answer_is_found_even_with_noise_around_it() {
    assert_eq!(
      parse_app_locales("warning: something\nLocales for com.foo for user 0 are [de-DE]\n"),
      Some(vec!["de-DE".to_string()])
    );
  }

  // -- package validation -------------------------------------------------

  #[test]
  fn real_package_names_are_accepted() {
    for package in [
      "com.android.settings",
      "com.example.app_2",
      "a.b",
      "com.google.android.gms",
    ] {
      assert_eq!(validate_package(package).expect("valid"), package);
    }
  }

  #[test]
  fn a_command_line_is_not_a_package_name() {
    for bad in [
      "",
      "com.foo; rm -rf /sdcard",
      "com.foo bar",
      "1com.foo",
      "com/foo",
      "com.foo\nrm -rf /",
    ] {
      assert!(validate_package(bad).is_err(), "{bad:?} must be refused");
    }
  }

  /// A package name pasted from a terminal usually arrives with a trailing
  /// newline. Trimming it is deliberate; a newline *inside* the name is still
  /// refused, which the case above covers.
  #[test]
  fn surrounding_whitespace_on_a_package_name_is_trimmed_not_refused() {
    assert_eq!(validate_package("  com.foo\n").expect("valid"), "com.foo");
  }

  // -- observed state -----------------------------------------------------

  fn props(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
      .iter()
      .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
      .collect()
  }

  /// The state on the real device: `persist.sys.locale` unset,
  /// `ro.product.locale` = `en-US`.
  #[test]
  fn an_untouched_device_reports_the_image_locale_as_effective() {
    let state = locale_state_from_props(&props(&[("ro.product.locale", "en-US")]), false);
    assert_eq!(state.effective, "en-US");
    assert_eq!(state.persist_sys_locale, None);
    assert_eq!(state.product_locale.as_deref(), Some("en-US"));
    assert_eq!(state.system_route, SystemLocaleRoute::LaunchFlag);
  }

  #[test]
  fn a_chosen_locale_wins_over_the_image_default() {
    let state = locale_state_from_props(
      &props(&[
        ("ro.product.locale", "en-US"),
        ("persist.sys.locale", "fr-FR"),
      ]),
      false,
    );
    assert_eq!(state.effective, "fr-FR");
  }

  /// `getprop` prints an empty value for an unset property, and "set but
  /// blank" is not a locale.
  #[test]
  fn a_blank_property_is_treated_as_unset() {
    let state = locale_state_from_props(
      &props(&[("persist.sys.locale", ""), ("ro.product.locale", "en-US")]),
      false,
    );
    assert_eq!(state.effective, "en-US");
    assert_eq!(state.persist_sys_locale, None);
  }

  #[test]
  fn a_device_with_no_locale_properties_at_all_says_unknown() {
    let state = locale_state_from_props(&props(&[]), false);
    assert_eq!(state.effective, "unknown");
  }

  /// The evidence shown to the user must change with the device, not be a
  /// fixed blurb: on an unrooted device the setprop route is listed as
  /// unusable and carries the refusal the device actually printed.
  #[test]
  fn the_setprop_route_is_reported_unusable_without_root_and_usable_with_it() {
    let unrooted = locale_state_from_props(&props(&[]), false);
    let setprop = unrooted
      .routes
      .iter()
      .find(|probe| probe.command.contains("setprop"))
      .expect("the setprop route is listed");
    assert!(!setprop.usable);
    assert!(setprop.answer.contains("dmesg"), "{setprop:?}");

    let rooted = locale_state_from_props(&props(&[]), true);
    assert_eq!(rooted.system_route, SystemLocaleRoute::RootProperty);
    assert!(
      rooted
        .routes
        .iter()
        .find(|probe| probe.command.contains("setprop"))
        .expect("listed")
        .usable
    );
  }

  #[test]
  fn the_launch_flag_route_is_always_offered() {
    let state = locale_state_from_props(&props(&[]), false);
    assert!(
      state
        .routes
        .iter()
        .any(|probe| probe.command.contains("-change-locale") && probe.usable)
    );
  }

  #[test]
  fn the_timezone_comes_off_the_property_map() {
    let state = timezone_state_from_props(&props(&[("persist.sys.timezone", "Asia/Yerevan")]));
    assert_eq!(state.current.as_deref(), Some("Asia/Yerevan"));
    assert_eq!(state.route, TimezoneRoute::AlarmService);
    assert_eq!(timezone_state_from_props(&props(&[])).current, None);
    assert_eq!(
      timezone_state_from_props(&props(&[("persist.sys.timezone", "  ")])).current,
      None
    );
  }

  /// Whatever the user typed, the flag carries the canonical spelling.
  #[test]
  fn the_launch_flag_is_canonical_however_it_was_typed() {
    assert_eq!(tag("PT_br").launch_flag(), vec!["-change-locale", "pt-BR"]);
  }

  #[test]
  fn helpers_never_hand_back_a_blank_string() {
    assert_eq!(first_line("  \n\n"), "(no output)");
    assert_eq!(first_line("\nfirst\nsecond"), "first");
    assert_eq!(or_no_output("   "), "(no output)");
    assert_eq!(or_no_output(" boom "), "boom");
  }
}
