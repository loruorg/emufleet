//! Per-device locale, timezone, clipboard, root and property settings.
//!
//! # What this module is really about: routes that lie
//!
//! Almost every "how to change X on an emulator" recipe on the internet is
//! either wrong on a current image, or right but silent when it fails. This
//! module exists because a settings control that *appears* to work and does
//! nothing is worse than no control at all, and four of the five routes here
//! have that failure mode. Everything below was measured on this machine
//! against a live **Pixel_9a** AVD
//! (`system-images/android-36/google_apis_playstore/arm64-v8a`, API 36 /
//! Android 16), platform-tools **36.0.0-13206524**, emulator **36.2.12.0**.
//!
//! ## The measurements, and what each one cost
//!
//! ```text
//! $ adb -s emulator-5554 shell cmd clipboard help
//! No shell command implementation.                      ← EXIT STATUS 0
//!
//! $ adb -s emulator-5554 shell dumpsys clipboard | wc -c
//! 0                                                     ← EXIT STATUS 0
//!
//! $ adb -s emulator-5554 shell cmd alarm set-timezone Not/AZone
//!                                                       ← EXIT STATUS 0, no output
//! $ adb -s emulator-5554 shell getprop persist.sys.timezone
//! Europe/Berlin                                         ← UNCHANGED. Silently ignored.
//!
//! $ adb -s emulator-5554 shell setprop persist.sys.locale en-US
//! Failed to set property 'persist.sys.locale' to 'en-US'.
//! See dmesg for error reason.                           ← exit 1 (honest, for once)
//!
//! $ adb -s emulator-5554 root
//! adbd cannot run as root in production builds          ← EXIT STATUS 0
//! ```
//!
//! Five different tools, four of which report success while doing nothing.
//! Two rules fall straight out of that and are enforced throughout this module:
//!
//! 1. **Validate before sending.** A value the tool would silently discard is
//!    refused here, with a message naming the value and the form expected.
//! 2. **Read back after writing.** Every setter re-reads the value it just
//!    wrote and compares. A write that did not land becomes
//!    [`SettingsError::NotApplied`], which carries what was asked for, what is
//!    actually there, and what to do about it. No setter in this module
//!    reports success on the strength of an exit code alone.
//!
//! ## What is actually available, per area
//!
//! | area | route | root? | verified |
//! |---|---|---|---|
//! | timezone, runtime | `cmd alarm set-timezone <Olson>` | no | yes, round trip |
//! | timezone, at boot | `-timezone <Area/Location>` launch flag | no | flag present in `-help-all` |
//! | locale, per app | `cmd locale set-app-locales <pkg> --locales <tag>` | no | yes, round trip |
//! | locale, system, at boot | `-change-locale` / `-change-language` / `-change-country` | no | flags present in `-help-all` |
//! | locale, system, runtime | `setprop persist.sys.locale` + framework restart | **yes** | refusal verified |
//! | root | `adb root` / `unroot` / `remount` | n/a | yes, all three |
//! | writable system | `-writable-system` launch flag + `adb remount` | yes | flag present, remount refusal verified |
//! | properties, read | `getprop` bulk | no | yes, 541 lines |
//! | properties, write | `setprop`, three prefixes only | no | yes, prefix by prefix |
//! | clipboard | emulator gRPC `EmulatorController/{get,set}Clipboard` | no | endpoint verified; **no client** |
//!
//! ## Layout
//!
//! - [`locale`] — BCP-47 and IANA validation, the locale and timezone routes.
//! - [`props`] — the `getprop` inspector, and the guarded `setprop` whose
//!   allowlist was measured rather than guessed.
//! - [`root_toggle`] — `adb root`/`unroot`/`remount` and `-writable-system`.
//! - [`clipboard`] — the clipboard routes, including the ones that do not
//!   exist and why.
//!
//! Pure logic (validators, parsers, planners, the launch-flag builder) is kept
//! out of the IO functions so it is unit-testable with no emulator attached.

pub mod boot;
pub mod clipboard;
pub mod locale;
pub mod mappings;
pub mod props;
pub mod root_toggle;

use crate::adb::AdbError;
use crate::adb::serial::{Serial, SerialError};
use crate::store::atomic_json;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Mutex;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Why a settings read or write did not do what was asked.
///
/// Typed rather than stringly because the frontend has to render four of these
/// very differently: a rejected value is a form error next to the field, a
/// missing root is an explanation with no retry button, a needed restart is a
/// prompt, and [`Self::NotApplied`] is the one that has to be loud, because it
/// means a tool reported success and lied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsError {
  /// The value never left the host. `reason` states the form expected.
  Invalid {
    field: &'static str,
    value: String,
    reason: String,
  },
  /// The tool exited zero and the value did not change.
  ///
  /// The whole reason every setter here reads back. `cmd alarm set-timezone`
  /// answers a bogus zone with exit 0 and no output; without a read-back the
  /// UI would show the new timezone and the device would keep the old one.
  NotApplied {
    what: String,
    requested: String,
    observed: String,
    hint: String,
  },
  /// The only route needs root, and this image will not give it.
  NeedsRoot { what: String, why: String },
  /// The setting is a launch flag: it cannot take effect until the next start.
  NeedsRestart { what: String, detail: String },
  /// There is no route at all here. `probed` is the evidence, so the UI can
  /// show what was tried instead of a shrug.
  Unsupported { what: String, probed: Vec<Probe> },
  /// The device could not be reached, or is not the device it claimed to be.
  Device(String),
  /// `adb` itself failed. The message is whatever the tool said.
  Tool(String),
}

/// One route that was tried, and what it answered. Shown to the user verbatim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
  /// The exact command line, so the user can run it themselves.
  pub command: String,
  /// What came back, trimmed. Empty output is recorded as `"(no output)"`.
  pub answer: String,
  /// Whether this route is usable.
  pub usable: bool,
}

impl Probe {
  pub fn new(command: impl Into<String>, answer: impl Into<String>, usable: bool) -> Self {
    let answer: String = answer.into();
    Self {
      command: command.into(),
      answer: if answer.trim().is_empty() {
        "(no output)".to_string()
      } else {
        answer.trim().to_string()
      },
      usable,
    }
  }
}

impl fmt::Display for SettingsError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Invalid {
        field,
        value,
        reason,
      } => write!(f, "{value:?} is not a usable {field}: {reason}"),
      Self::NotApplied {
        what,
        requested,
        observed,
        hint,
      } => write!(
        f,
        "The device accepted {what} = {requested:?} without complaint and is still reporting \
         {observed:?}. {hint}"
      ),
      Self::NeedsRoot { what, why } => write!(f, "{what} needs root on this device. {why}"),
      Self::NeedsRestart { what, detail } => {
        write!(f, "{what} only takes effect on the next start. {detail}")
      }
      Self::Unsupported { what, probed } => {
        write!(f, "{what} is not available on this device.")?;
        for probe in probed {
          write!(f, "\n  {} -> {}", probe.command, probe.answer)?;
        }
        Ok(())
      }
      Self::Device(message) | Self::Tool(message) => f.write_str(message),
    }
  }
}

impl std::error::Error for SettingsError {}

impl From<AdbError> for SettingsError {
  fn from(error: AdbError) -> Self {
    match error {
      AdbError::Serial(e) => Self::Device(e.to_string()),
      AdbError::ProductionBuild { serial } => Self::NeedsRoot {
        what: "This".to_string(),
        why: AdbError::ProductionBuild { serial }.to_string(),
      },
      other => Self::Tool(other.to_string()),
    }
  }
}

impl From<SerialError> for SettingsError {
  fn from(error: SerialError) -> Self {
    Self::Device(error.to_string())
  }
}

/// Commands hand the frontend a string, so this is the one conversion they need.
impl From<SettingsError> for String {
  fn from(error: SettingsError) -> Self {
    error.to_string()
  }
}

/// Shorthand for the many fallible operations in this module.
pub type SettingsResult<T> = Result<T, SettingsError>;

// ---------------------------------------------------------------------------
// Persisted per-device settings
// ---------------------------------------------------------------------------

/// What the user asked for, remembered across restarts.
///
/// Separate from the *observed* state on purpose. Three of these settings can
/// only be applied by a launch flag, so between the user choosing a value and
/// the next start, "what you asked for" and "what the device is doing" are
/// genuinely different things, and a UI that conflates them tells the user a
/// restart already happened. [`DeviceSettings`] carries both.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DesiredSettings {
  /// BCP-47 tag for `-change-locale`, e.g. `fr-FR`. `None` leaves the image
  /// default alone.
  pub locale: Option<String>,
  /// IANA zone for `-timezone`, e.g. `Europe/Paris`. `None` means "use the
  /// host's", which is what the emulator does by default.
  pub timezone: Option<String>,
  /// Add `-writable-system` to the next launch.
  pub writable_system: bool,
  /// Ask the emulator to share its clipboard with the host. See [`clipboard`]
  /// for exactly how far this currently reaches.
  pub clipboard_sync: bool,
  /// Battery, link shaping and pin set at each start.
  pub boot: boot::BootState,
  /// The folder of this computer that the device has. See [`crate::folder`].
  pub folder: Option<String>,
}

/// The desired settings for every device, persisted to `device-settings.json`.
///
/// Written through [`atomic_json`] like every other document in this app, so a
/// crash mid-write cannot leave a half file. Kept beside `devices.json` in the
/// devices directory rather than in it, so a settings write can never corrupt
/// the device catalogue.
#[derive(Debug)]
pub struct SettingsStore {
  settings: Mutex<HashMap<String, DesiredSettings>>,
  data_path: PathBuf,
  load_warning: Option<String>,
}

impl SettingsStore {
  /// Load the store that lives beside `devices.json` in `devices_dir`.
  pub fn new(devices_dir: PathBuf) -> Self {
    let data_path = devices_dir.join("device-settings.json");
    let load: atomic_json::Load<HashMap<String, DesiredSettings>> =
      atomic_json::load_json(&data_path, &atomic_json::now_stamp());
    let (loaded, warning) = load.into_parts();
    let warning = warning.map(|w| format!("device-settings.json {w}"));
    if let Some(warning) = &warning {
      log::error!("{warning}");
    }
    Self {
      settings: Mutex::new(loaded.unwrap_or_default()),
      data_path,
      load_warning: warning,
    }
  }

  /// A human-readable warning about the last load, if it was not clean.
  pub fn load_warning(&self) -> Option<String> {
    self.load_warning.clone()
  }

  /// One device's desired settings; the default when it has none yet.
  pub fn get(&self, device_id: &str) -> DesiredSettings {
    self
      .settings
      .lock()
      .ok()
      .and_then(|map| map.get(device_id).cloned())
      .unwrap_or_default()
  }

  /// Mutate one device's settings and persist the whole document.
  ///
  /// The lock is taken and released inside this function and the write happens
  /// while it is held, so the file and the map can never disagree. It is a
  /// `std::sync::Mutex` and there is no `.await` anywhere in here, which is
  /// what keeps `clippy::await_holding_lock` satisfied at every call site.
  pub fn update(
    &self,
    device_id: &str,
    edit: impl FnOnce(&mut DesiredSettings),
  ) -> Result<DesiredSettings, String> {
    let mut map = self
      .settings
      .lock()
      .map_err(|e| format!("device settings lock: {e}"))?;
    let entry = map.entry(device_id.to_string()).or_default();
    edit(entry);
    let updated = entry.clone();
    atomic_json::write_json(&self.data_path, &*map)?;
    Ok(updated)
  }

  /// Drop a device's settings, on delete.
  pub fn forget(&self, device_id: &str) -> Result<(), String> {
    let mut map = self
      .settings
      .lock()
      .map_err(|e| format!("device settings lock: {e}"))?;
    if map.remove(device_id).is_none() {
      return Ok(());
    }
    atomic_json::write_json(&self.data_path, &*map)
  }
}

// ---------------------------------------------------------------------------
// The launch flags these settings turn into
// ---------------------------------------------------------------------------

/// Build the emulator launch flags a device's desired settings imply.
///
/// Pure, so the exact argv is unit-testable without launching anything. This
/// is the function `emulator.rs` calls; see the module docs there for where it
/// goes in the command line.
///
/// Every flag here was read out of this SDK's `emulator -help-all`
/// (36.2.12.0) rather than remembered:
///
/// ```text
/// -timezone <timezone>            use this timezone instead of the host's default
/// -change-locale <locale>         use this locale instead of the current one. Restarts the framework.
/// -writable-system                make system & vendor image writable after 'adb remount'
/// ```
///
/// An invalid stored value is **dropped rather than passed on**. A launch is
/// not the place to discover that a timezone is misspelled: the emulator would
/// either refuse to start or start with the wrong zone, and neither is
/// attributable to a settings screen the user visited days ago. The setters
/// validate on the way in, so a value can only be bad here if the file was
/// hand-edited.
pub fn launch_flags(settings: &DesiredSettings) -> Vec<String> {
  let mut flags = Vec::new();
  if let Some(timezone) = &settings.timezone
    && locale::validate_timezone(timezone).is_ok()
  {
    flags.push("-timezone".to_string());
    flags.push(timezone.clone());
  }
  if let Some(locale) = &settings.locale
    && let Ok(tag) = locale::validate_language_tag(locale)
  {
    flags.extend(tag.launch_flag());
  }
  if settings.writable_system {
    flags.push("-writable-system".to_string());
  }
  flags.extend(settings.boot.launch_flags());
  flags
}

/// The flags a start passes: [`launch_flags`] without `-change-locale` when
/// the guest already took that locale. Pure.
///
/// `-change-locale` restarts the framework and makes the start a cold boot,
/// also when the locale already agrees. The guest keeps the locale it took
/// (`persist.sys.locale` is on `/data`), so the flag is needed once for each
/// change, and again after a wipe, which the caller shows by passing `None`.
pub fn start_flags(settings: &DesiredSettings, applied_locale: Option<&str>) -> Vec<String> {
  let already = matches!(
    (&settings.locale, applied_locale),
    (Some(wanted), Some(applied)) if locale::locales_match(wanted, applied)
  );
  if !already {
    return launch_flags(settings);
  }
  launch_flags(&DesiredSettings {
    locale: None,
    ..settings.clone()
  })
}

// ---------------------------------------------------------------------------
// The aggregate the settings screen reads
// ---------------------------------------------------------------------------

/// Everything the settings screen needs for one device, in one round.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSettings {
  pub device_id: String,
  /// The serial that was proved to belong to this device.
  pub serial: String,
  /// What the user asked for. May differ from the observed state until a
  /// restart.
  pub desired: DesiredSettings,
  pub locale: locale::LocaleState,
  pub timezone: locale::TimezoneState,
  pub root: root_toggle::RootState,
  pub clipboard: clipboard::ClipboardState,
  pub writable_system: root_toggle::WritableSystemState,
  /// Every route to a writable `/system`, with what each one says here. Shown
  /// beside the toggle so a switch that is on but not yet in force explains
  /// itself instead of looking broken.
  pub writable_system_routes: Vec<Probe>,
  /// A warning about the settings document itself, when the last load was not
  /// clean. Surfaced rather than swallowed, exactly as `devices.json` is.
  pub store_warning: Option<String>,
  /// True when `desired` names something the running emulator was not started
  /// with, so the UI can offer a restart instead of pretending it applied.
  pub restart_required: bool,
  /// Human-readable list of what a restart would change. Empty when
  /// `restart_required` is false.
  pub restart_reasons: Vec<String>,
  /// The flags these settings add to the next start, from [`start_flags`].
  pub launch_flags: Vec<String>,
}

/// What a device will start with, read without the device. Answers for a
/// stopped device too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredSettings {
  pub desired: DesiredSettings,
  /// The flags these settings add to the next start, from [`start_flags`].
  pub launch_flags: Vec<String>,
  pub store_warning: Option<String>,
}

/// Decide whether the running emulator matches what the user asked for. Pure.
///
/// Compared against the *observed* values rather than against a record of the
/// last launch, because the record is the thing most likely to be wrong: the
/// app may have been restarted, or the emulator started by hand. What is on
/// the device is the only fact available.
///
/// The locale comparison is deliberately loose. `-change-locale fr-FR` leaves
/// `persist.sys.locale` reading `fr-FR`, but an image whose default is `en-US`
/// reports that through `ro.product.locale` with `persist.sys.locale` unset —
/// so "unset" is treated as matching whatever the image default is, and only a
/// genuine disagreement counts.
pub fn restart_reasons(
  desired: &DesiredSettings,
  locale_state: &locale::LocaleState,
  timezone_state: &locale::TimezoneState,
  writable: &root_toggle::WritableSystemState,
) -> Vec<String> {
  let mut reasons = Vec::new();
  if let Some(wanted) = &desired.locale
    && !locale::locales_match(wanted, &locale_state.effective)
  {
    reasons.push(format!(
      "the system locale is {}, not {wanted}",
      locale_state.effective
    ));
  }
  if let Some(wanted) = &desired.timezone
    && timezone_state.current.as_deref() != Some(wanted.as_str())
  {
    reasons.push(format!(
      "the timezone is {}, not {wanted}",
      timezone_state.current.as_deref().unwrap_or("unset")
    ));
  }
  if desired.writable_system && !writable.active {
    reasons.push("the system image is not writable in this session".to_string());
  }
  reasons
}

/// The serial for a device id, proved to still be that device.
///
/// Every command in this area goes through it. The proof is not optional: a
/// console port is a lease, and a settings write aimed at a stale port
/// reconfigures **someone else's emulator** — changing a stranger's timezone
/// or locale with no error and no way for the user to tell.
pub async fn resolve(
  adb: &crate::adb::Adb,
  devices: &crate::device::DeviceStore,
  device_id: &str,
) -> SettingsResult<Serial> {
  let device = devices
    .get(device_id)
    .ok_or_else(|| SettingsError::Device(format!("No device with id {device_id:?}.")))?;
  Ok(crate::adb::serial::resolve_device(adb, &device).await?)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn settings() -> DesiredSettings {
    DesiredSettings::default()
  }

  // -- launch flags -------------------------------------------------------

  /// C2: a locale the guest already took is not sent again, because the
  /// flag makes every start a cold boot.
  #[test]
  fn a_locale_the_guest_already_took_is_not_sent_again() {
    let wanted = DesiredSettings {
      locale: Some("fr-FR".to_string()),
      timezone: Some("Europe/Paris".to_string()),
      ..DesiredSettings::default()
    };
    assert_eq!(
      start_flags(&wanted, None),
      vec!["-timezone", "Europe/Paris", "-change-locale", "fr-FR"]
    );
    assert_eq!(
      start_flags(&wanted, Some("fr-FR")),
      vec!["-timezone", "Europe/Paris"]
    );
    assert_eq!(
      start_flags(&wanted, Some("de-DE")),
      vec!["-timezone", "Europe/Paris", "-change-locale", "fr-FR"],
      "a different locale is sent"
    );
  }

  #[test]
  fn no_settings_means_no_flags() {
    assert!(launch_flags(&settings()).is_empty());
  }

  #[test]
  fn a_timezone_becomes_the_flag_from_help_all() {
    let mut wanted = settings();
    wanted.timezone = Some("Europe/Paris".to_string());
    assert_eq!(launch_flags(&wanted), vec!["-timezone", "Europe/Paris"]);
  }

  #[test]
  fn a_locale_becomes_change_locale_in_canonical_case() {
    let mut wanted = settings();
    // Deliberately the wrong case: the flag must carry the canonical form.
    wanted.locale = Some("fr-fr".to_string());
    assert_eq!(launch_flags(&wanted), vec!["-change-locale", "fr-FR"]);
  }

  #[test]
  fn writable_system_is_a_bare_flag() {
    let mut wanted = settings();
    wanted.writable_system = true;
    assert_eq!(launch_flags(&wanted), vec!["-writable-system"]);
  }

  #[test]
  fn every_setting_at_once_produces_every_flag() {
    let wanted = DesiredSettings {
      locale: Some("ja-JP".to_string()),
      timezone: Some("Asia/Tokyo".to_string()),
      writable_system: true,
      clipboard_sync: true,
      boot: boot::BootState {
        link: Some(crate::widgets::network::NetworkShaping::from_profile(
          crate::widgets::network::LinkProfile::Edge,
        )),
        ..boot::BootState::default()
      },
      folder: None,
    };
    assert_eq!(
      launch_flags(&wanted),
      vec![
        "-timezone",
        "Asia/Tokyo",
        "-change-locale",
        "ja-JP",
        "-writable-system",
        "-netspeed",
        "edge",
        "-netdelay",
        "edge"
      ]
    );
  }

  /// Clipboard sync is not a launch flag on this emulator build. If it ever
  /// silently became one, this test is what notices.
  #[test]
  fn clipboard_sync_contributes_no_launch_flag() {
    let mut wanted = settings();
    wanted.clipboard_sync = true;
    assert!(launch_flags(&wanted).is_empty());
  }

  /// A hand-edited or downgraded file must not turn into a launch the emulator
  /// refuses, or worse one it accepts with the wrong value.
  #[test]
  fn a_corrupt_stored_value_is_dropped_rather_than_passed_to_the_emulator() {
    let wanted = DesiredSettings {
      locale: Some("not a locale".to_string()),
      timezone: Some("PST".to_string()),
      writable_system: false,
      clipboard_sync: false,
      ..DesiredSettings::default()
    };
    assert!(
      launch_flags(&wanted).is_empty(),
      "an unusable stored value must never reach the command line"
    );
  }

  // -- restart detection --------------------------------------------------

  fn locale_state(effective: &str) -> locale::LocaleState {
    locale::LocaleState {
      effective: effective.to_string(),
      persist_sys_locale: None,
      product_locale: Some(effective.to_string()),
      routes: Vec::new(),
      system_route: locale::SystemLocaleRoute::LaunchFlag,
    }
  }

  fn timezone_state(current: Option<&str>) -> locale::TimezoneState {
    locale::TimezoneState {
      current: current.map(str::to_string),
      route: locale::TimezoneRoute::AlarmService,
    }
  }

  fn writable(active: bool) -> root_toggle::WritableSystemState {
    root_toggle::WritableSystemState {
      requested: false,
      active,
      detail: String::new(),
    }
  }

  #[test]
  fn nothing_desired_means_no_restart() {
    assert!(
      restart_reasons(
        &settings(),
        &locale_state("en-US"),
        &timezone_state(Some("UTC")),
        &writable(false)
      )
      .is_empty()
    );
  }

  #[test]
  fn a_locale_that_already_matches_needs_no_restart() {
    let mut wanted = settings();
    wanted.locale = Some("en-US".to_string());
    assert!(
      restart_reasons(
        &wanted,
        &locale_state("en-US"),
        &timezone_state(None),
        &writable(false)
      )
      .is_empty()
    );
  }

  #[test]
  fn a_locale_that_does_not_match_names_both_values() {
    let mut wanted = settings();
    wanted.locale = Some("fr-FR".to_string());
    let reasons = restart_reasons(
      &wanted,
      &locale_state("en-US"),
      &timezone_state(None),
      &writable(false),
    );
    assert_eq!(reasons.len(), 1);
    assert!(reasons[0].contains("en-US"), "{reasons:?}");
    assert!(reasons[0].contains("fr-FR"), "{reasons:?}");
  }

  #[test]
  fn an_unset_timezone_reads_as_unset_rather_than_as_a_blank() {
    let mut wanted = settings();
    wanted.timezone = Some("Europe/Paris".to_string());
    let reasons = restart_reasons(
      &wanted,
      &locale_state("en-US"),
      &timezone_state(None),
      &writable(false),
    );
    assert_eq!(reasons.len(), 1);
    assert!(reasons[0].contains("unset"), "{reasons:?}");
  }

  #[test]
  fn a_writable_system_that_never_took_effect_is_a_restart_reason() {
    let mut wanted = settings();
    wanted.writable_system = true;
    let reasons = restart_reasons(
      &wanted,
      &locale_state("en-US"),
      &timezone_state(None),
      &writable(false),
    );
    assert_eq!(reasons.len(), 1);
    assert!(reasons[0].contains("writable"), "{reasons:?}");
    // …and once it is active, it stops being one.
    assert!(
      restart_reasons(
        &wanted,
        &locale_state("en-US"),
        &timezone_state(None),
        &writable(true)
      )
      .is_empty()
    );
  }

  // -- error messages -----------------------------------------------------

  /// The error that exists because `cmd alarm set-timezone` exits 0 on a zone
  /// it discards. It has to say all three things or it is not actionable.
  #[test]
  fn not_applied_names_the_request_the_reality_and_the_next_step() {
    let message = SettingsError::NotApplied {
      what: "the timezone".to_string(),
      requested: "Not/AZone".to_string(),
      observed: "Europe/Berlin".to_string(),
      hint: "Use an IANA zone such as Europe/Paris.".to_string(),
    }
    .to_string();
    assert!(message.contains("Not/AZone"), "{message}");
    assert!(message.contains("Europe/Berlin"), "{message}");
    assert!(message.contains("Europe/Paris"), "{message}");
  }

  #[test]
  fn unsupported_shows_every_route_that_was_tried() {
    let message = SettingsError::Unsupported {
      what: "Reading the clipboard".to_string(),
      probed: vec![
        Probe::new("adb shell cmd clipboard get-primary", "", false),
        Probe::new(
          "adb shell dumpsys clipboard",
          "No shell command implementation.",
          false,
        ),
      ],
    }
    .to_string();
    assert!(message.contains("cmd clipboard"), "{message}");
    assert!(message.contains("dumpsys clipboard"), "{message}");
  }

  /// A route that answered with nothing at all is the most confusing kind of
  /// evidence, so it is recorded as words rather than as a blank.
  #[test]
  fn an_empty_probe_answer_is_recorded_as_no_output() {
    assert_eq!(
      Probe::new("adb shell dumpsys clipboard", "   \n ", false).answer,
      "(no output)"
    );
  }

  #[test]
  fn an_invalid_value_names_the_field_and_the_expected_form() {
    let message = SettingsError::Invalid {
      field: "timezone",
      value: "PST".to_string(),
      reason: "abbreviations are not zoneinfo names".to_string(),
    }
    .to_string();
    assert!(message.contains("PST"), "{message}");
    assert!(message.contains("timezone"), "{message}");
    assert!(message.contains("zoneinfo"), "{message}");
  }

  /// A production build reaching this layer must keep saying it is permanent,
  /// or the UI offers a retry that can never succeed.
  #[test]
  fn a_production_build_survives_the_conversion_from_an_adb_error() {
    let converted: SettingsError = AdbError::ProductionBuild {
      serial: "emulator-5554".to_string(),
    }
    .into();
    let SettingsError::NeedsRoot { why, .. } = &converted else {
      panic!("expected NeedsRoot, got {converted:?}");
    };
    assert!(why.contains("permanent"), "{why}");
  }

  #[test]
  fn a_wrong_avd_survives_the_conversion_as_a_device_error() {
    let converted: SettingsError = SerialError::WrongAvd {
      serial: "emulator-5554".to_string(),
      expected: "a".to_string(),
      found: "b".to_string(),
    }
    .into();
    assert!(
      matches!(converted, SettingsError::Device(_)),
      "{converted:?}"
    );
    assert!(converted.to_string().contains("nothing was done"));
  }

  // -- the store ----------------------------------------------------------

  fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
      "emufleet-devsettings-{name}-{}-{}",
      std::process::id(),
      std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
  }

  #[test]
  fn an_unknown_device_reads_as_the_default_rather_than_an_error() {
    let dir = temp_dir("unknown");
    let store = SettingsStore::new(dir.clone());
    assert_eq!(store.get("nope"), DesiredSettings::default());
    std::fs::remove_dir_all(&dir).ok();
  }

  #[test]
  fn settings_survive_a_reload_because_they_are_written_on_update() {
    let dir = temp_dir("roundtrip");
    {
      let store = SettingsStore::new(dir.clone());
      store
        .update("dev-1", |s| {
          s.timezone = Some("Europe/Paris".to_string());
          s.writable_system = true;
        })
        .expect("update");
    }
    let reloaded = SettingsStore::new(dir.clone());
    let settings = reloaded.get("dev-1");
    assert_eq!(settings.timezone.as_deref(), Some("Europe/Paris"));
    assert!(settings.writable_system);
    assert!(reloaded.load_warning().is_none());
    std::fs::remove_dir_all(&dir).ok();
  }

  #[test]
  fn one_devices_settings_do_not_disturb_another() {
    let dir = temp_dir("isolation");
    let store = SettingsStore::new(dir.clone());
    store
      .update("a", |s| s.locale = Some("fr-FR".to_string()))
      .expect("a");
    store
      .update("b", |s| s.locale = Some("ja-JP".to_string()))
      .expect("b");
    assert_eq!(store.get("a").locale.as_deref(), Some("fr-FR"));
    assert_eq!(store.get("b").locale.as_deref(), Some("ja-JP"));
    std::fs::remove_dir_all(&dir).ok();
  }

  #[test]
  fn forgetting_a_device_removes_only_that_device_and_tolerates_a_repeat() {
    let dir = temp_dir("forget");
    let store = SettingsStore::new(dir.clone());
    store
      .update("a", |s| s.locale = Some("fr-FR".to_string()))
      .expect("a");
    store.update("b", |s| s.writable_system = true).expect("b");
    store.forget("a").expect("forget");
    assert_eq!(store.get("a"), DesiredSettings::default());
    assert!(store.get("b").writable_system);
    // Deleting a device twice must not be an error.
    store.forget("a").expect("second forget is a no-op");
    std::fs::remove_dir_all(&dir).ok();
  }

  /// The settings document lives *beside* `devices.json`, never inside it: a
  /// settings write must not be able to damage the device catalogue.
  #[test]
  fn the_document_is_its_own_file_beside_the_catalogue() {
    let dir = temp_dir("path");
    let store = SettingsStore::new(dir.clone());
    store.update("a", |s| s.writable_system = true).expect("a");
    assert!(dir.join("device-settings.json").is_file());
    assert!(
      !dir.join("devices.json").exists(),
      "the catalogue must not be touched"
    );
    std::fs::remove_dir_all(&dir).ok();
  }

  #[test]
  fn desired_settings_serialise_as_camel_case_for_the_frontend() {
    let json = serde_json::to_string(&DesiredSettings {
      locale: Some("fr-FR".to_string()),
      timezone: None,
      writable_system: true,
      clipboard_sync: false,
      ..DesiredSettings::default()
    })
    .expect("serialize");
    assert!(json.contains("\"writableSystem\":true"), "{json}");
    assert!(json.contains("\"clipboardSync\":false"), "{json}");
  }

  /// Records written before a field existed must load, not blow the file away.
  #[test]
  fn an_older_document_without_the_newer_fields_still_loads() {
    let parsed: DesiredSettings =
      serde_json::from_str(r#"{"locale":"fr-FR"}"#).expect("older shape must load");
    assert_eq!(parsed.locale.as_deref(), Some("fr-FR"));
    assert!(!parsed.writable_system);
    assert_eq!(parsed.timezone, None);
  }
}
