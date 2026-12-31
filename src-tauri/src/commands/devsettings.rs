//! The per-device settings command surface: locale, timezone, clipboard, root
//! and properties.
//!
//! All of the real work lives in [`crate::devsettings`], which knows nothing
//! about Tauri. This module is the glue: prove the device id still names the
//! device it claims to, call the service layer, persist what the user asked
//! for, and hand back something serialisable.
//!
//! # Every command is `async`
//!
//! A `#[tauri::command] pub fn` compiles to `ExecutionContext::Blocking` and
//! runs inline on the IPC thread; one wedged `adb` call there freezes the
//! window. Every command here is an `async fn`, and every process wait inside
//! them is enforced on a blocking worker by [`crate::adb::capture_async`].
//!
//! # Every command proves the device first
//!
//! A console port is a lease that the pool re-issues the moment a device stops,
//! so a stale record can name a different emulator by the time a command runs.
//! That matters more here than almost anywhere else: this area *writes*
//! settings. `set_timezone` against a stale port changes a **stranger's**
//! timezone, and `set_property` a stranger's properties, both silently and
//! with no way for the user to notice.
//! [`crate::devsettings::resolve`] asks the console at that port which AVD it
//! is running and refuses if the answer is not the device the caller named.
//!
//! # Nothing here trusts an exit code
//!
//! Four of the five tools this module drives report success while doing
//! nothing: `cmd alarm set-timezone` on an unknown zone, `setprop` on a name
//! containing a space, `cmd clipboard` on everything, and `adb root` on a
//! production build. Each setter validates before sending and re-reads after,
//! and the read-back is what the answer is built from. See the
//! [`crate::devsettings`] module docs for the captured output.
//!
//! # Persistence
//!
//! Three of these settings are launch flags and cannot take effect until the
//! next start. What the user asked for is kept in
//! [`crate::devsettings::SettingsStore`] and turned into a command line by
//! [`crate::devsettings::start_flags`]. A stopped device takes them too: they
//! are validated and stored, and each reply carries the exact flags of the
//! next start. The replies keep "asked for" and "observed" apart, so the UI
//! cannot show a restart that has not happened.

use crate::adb::Adb;
use crate::adb::serial::Serial;
use crate::device::{Device, DeviceStatus, DeviceStore};
use crate::devsettings::{
  self, DeviceSettings, SettingsError, SettingsResult, SettingsStore, StoredSettings,
  boot::BootState, clipboard, locale, mappings::Mappings, props, root_toggle,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

/// The device record for an id.
fn record(id: &str, devices: &DeviceStore) -> SettingsResult<Device> {
  devices
    .get(id)
    .ok_or_else(|| SettingsError::Device(format!("No device with id {id:?}.")))
}

/// Resolve a device id to an `adb` and a serial proved to belong to it.
async fn target(id: &str, devices: &DeviceStore) -> SettingsResult<(Adb, Serial)> {
  let adb = Adb::detect()?;
  let serial = devsettings::resolve(&adb, devices, id).await?;
  Ok((adb, serial))
}

/// The shared resolve step, kept as its own function so every command reads
/// the same and none can skip it.
async fn target_for(id: &str, devices: &DeviceStore) -> Result<(Adb, Serial), String> {
  Ok(target(id, devices).await?)
}

/// Where a launch-flag setting goes.
enum Reach {
  /// The device runs: apply now where possible, and store.
  Live(Adb, Serial),
  /// The device is stopped: store for the next start.
  Stored,
}

/// Decide where a launch-flag setting goes. A device that is starting or
/// stopping can take it neither now nor safely later, so it is refused with
/// the reason.
async fn reach(id: &str, devices: &DeviceStore) -> SettingsResult<Reach> {
  let device = record(id, devices)?;
  match device.status {
    DeviceStatus::Running => {
      let (adb, serial) = target(id, devices).await?;
      Ok(Reach::Live(adb, serial))
    }
    DeviceStatus::Stopped | DeviceStatus::Error => Ok(Reach::Stored),
    DeviceStatus::Booting | DeviceStatus::Stopping | DeviceStatus::NotResponding => {
      Err(SettingsError::Device(format!(
        "{} is starting or stopping. Try again when it runs or is stopped.",
        device.display_name
      )))
    }
  }
}

/// The flags a device's stored settings add to its next start.
fn next_flags(id: &str, devices: &DeviceStore, settings: &SettingsStore) -> Vec<String> {
  let applied = devices.get(id).and_then(|device| device.applied_locale);
  devsettings::start_flags(&settings.get(id), applied.as_deref())
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// Every per-device setting of a running device, in one round.
///
/// One command rather than six: the bulk `getprop` it needs answers the
/// locale, the timezone, the root prediction and the property inspector at
/// once, and the screen cannot show values from two moments.
#[tauri::command]
pub async fn get_device_settings(
  id: String,
  devices: State<'_, DeviceStore>,
  settings: State<'_, SettingsStore>,
) -> Result<DeviceSettings, String> {
  let (adb, serial) = target(&id, &devices).await?;
  let desired = settings.get(&id);

  let properties = props::read_properties(&adb, &serial).await?;
  let is_root = root_toggle::is_root(&adb, &serial).await?;
  let mounts = root_toggle::read_mounts(&adb, &serial).await?;

  let locale_state = locale::locale_state_from_props(&properties, is_root);
  let timezone_state = locale::timezone_state_from_props(&properties);
  let root = root_toggle::predict_root(&properties, is_root);
  let writable_system = root_toggle::writable_system_state(desired.writable_system, &mounts);
  let clipboard_state = clipboard::read_state(&adb, &serial).await?;

  let restart_reasons =
    devsettings::restart_reasons(&desired, &locale_state, &timezone_state, &writable_system);

  Ok(DeviceSettings {
    device_id: id.clone(),
    serial: serial.as_str().to_string(),
    launch_flags: next_flags(&id, &devices, &settings),
    desired,
    locale: locale_state,
    timezone: timezone_state,
    writable_system_routes: root_toggle::writable_system_routes(&writable_system, &root),
    root,
    clipboard: clipboard_state,
    writable_system,
    restart_required: !restart_reasons.is_empty(),
    restart_reasons,
    store_warning: settings.load_warning(),
  })
}

/// What a device will start with, read without the device. Works for a
/// stopped device, and shows the exact flags of the next start.
#[tauri::command]
pub async fn stored_device_settings(
  id: String,
  devices: State<'_, DeviceStore>,
  settings: State<'_, SettingsStore>,
) -> Result<StoredSettings, String> {
  record(&id, &devices)?;
  Ok(StoredSettings {
    desired: settings.get(&id),
    launch_flags: next_flags(&id, &devices, &settings),
    store_warning: settings.load_warning(),
  })
}

/// A warning about `device-settings.json`, when the last load was not clean.
#[tauri::command]
pub async fn device_settings_warning(
  settings: State<'_, SettingsStore>,
) -> Result<Option<String>, String> {
  Ok(settings.load_warning())
}

/// Drop a device's stored settings, when the device is deleted. Idempotent.
#[tauri::command]
pub async fn forget_device_settings(
  id: String,
  app: AppHandle,
  settings: State<'_, SettingsStore>,
) -> Result<(), String> {
  settings.forget(&id)?;
  crate::folder::changed(&app, &id);
  Ok(())
}

// ---------------------------------------------------------------------------
// Locale
// ---------------------------------------------------------------------------

/// Which locale is being changed.
///
/// The system locale is a launch flag and needs a restart; a per-app locale
/// takes effect now but changes one app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "scope")]
pub enum LocaleTarget {
  /// The whole device, applied by `-change-locale` on the next start. A
  /// `None` locale clears the stored value: no locale flag at the next start.
  System { locale: Option<String> },
  /// One app, applied now by `cmd locale set-app-locales`. A `None` locale
  /// clears the override and returns the app to the system locale.
  App {
    package: String,
    locale: Option<String>,
  },
}

/// What a locale change did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocaleChange {
  /// The canonical tag that was stored or applied.
  pub locale: Option<String>,
  /// True when the device already shows it; false when a restart is needed.
  pub applied_now: bool,
  /// The flags the next start carries for the stored settings.
  pub launch_flags: Vec<String>,
  /// A sentence the UI can show as-is.
  pub message: String,
}

/// Change the device locale, or one app's locale override.
///
/// There is no route to the system locale on a running unrooted device: `cmd
/// locale` is per app, `setprop persist.sys.locale` is refused for the shell
/// user, and a `SET_LOCALE` broadcast needs a helper APK. So the system locale
/// is stored and applied by `-change-locale` on the next start. A stopped
/// device takes the stored value too. On a rooted device the property is also
/// written now; the framework still has to restart to show it.
#[tauri::command]
pub async fn set_locale(
  id: String,
  target: LocaleTarget,
  devices: State<'_, DeviceStore>,
  settings: State<'_, SettingsStore>,
) -> Result<LocaleChange, String> {
  match target {
    LocaleTarget::App { package, locale } => {
      let (adb, serial) = target_for(&id, &devices).await?;
      let applied = locale::set_app_locale(&adb, &serial, &package, locale.as_deref()).await?;
      let shown = applied.first().cloned();
      Ok(LocaleChange {
        locale: shown.clone(),
        applied_now: true,
        launch_flags: Vec::new(),
        message: match shown {
          Some(tag) => format!("{package} now runs in {tag}."),
          None => format!("{package} follows the system locale again."),
        },
      })
    }
    LocaleTarget::System { locale: None } => {
      record(&id, &devices)?;
      settings
        .update(&id, |s| s.locale = None)
        .map_err(SettingsError::Tool)?;
      Ok(LocaleChange {
        locale: None,
        applied_now: false,
        launch_flags: next_flags(&id, &devices, &settings),
        message: "Cleared. The next start passes no locale, and the device keeps the language it                   has now."
          .to_string(),
      })
    }
    LocaleTarget::System {
      locale: Some(wanted),
    } => {
      let tag = locale::validate_language_tag(&wanted)?;
      let canonical = tag.to_bcp47();
      let reach = reach(&id, &devices).await?;
      settings
        .update(&id, |s| s.locale = Some(canonical.clone()))
        .map_err(SettingsError::Tool)?;
      let launch_flags = next_flags(&id, &devices, &settings);
      let on_next_start = LocaleChange {
        locale: Some(canonical.clone()),
        applied_now: false,
        launch_flags: launch_flags.clone(),
        message: format!(
          "Saved. The device starts in {canonical} next time. The emulator cold boots to apply it."
        ),
      };
      let Reach::Live(adb, serial) = reach else {
        return Ok(on_next_start);
      };
      if !root_toggle::is_root(&adb, &serial).await? {
        return Ok(on_next_start);
      }
      let entry =
        props::set_property(&adb, &serial, locale::PROP_PERSIST_LOCALE, &canonical, true).await?;
      Ok(LocaleChange {
        locale: Some(entry.value),
        applied_now: false,
        launch_flags,
        message: format!(
          "persist.sys.locale is now {canonical}. Restart the device to show the new language."
        ),
      })
    }
  }
}

/// One app's current locale override.
#[tauri::command]
pub async fn get_app_locale(
  id: String,
  package: String,
  devices: State<'_, DeviceStore>,
) -> Result<Vec<String>, String> {
  let (adb, serial) = target_for(&id, &devices).await?;
  Ok(locale::get_app_locale(&adb, &serial, &package).await?)
}

// ---------------------------------------------------------------------------
// Timezone
// ---------------------------------------------------------------------------

/// What a timezone change did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimezoneChange {
  /// The zone the device reports now, read back. `None` when the stored zone
  /// was cleared or the device is stopped.
  pub timezone: Option<String>,
  /// True when the running device took the zone now.
  pub applied_now: bool,
  /// The flags the next start carries for the stored settings.
  pub launch_flags: Vec<String>,
  pub message: String,
}

/// Set the device timezone, or clear the stored one.
///
/// On a running device the zone is applied now with automatic timezone off,
/// read back, and stored for the next start. On a stopped device it is
/// validated and stored. `None` clears the stored zone; a running device goes
/// back to automatic timezone, which follows the host.
#[tauri::command]
pub async fn set_timezone(
  id: String,
  timezone: Option<String>,
  devices: State<'_, DeviceStore>,
  settings: State<'_, SettingsStore>,
) -> Result<TimezoneChange, String> {
  let Some(wanted) = timezone else {
    let reach = reach(&id, &devices).await?;
    if let Reach::Live(adb, serial) = &reach {
      locale::set_automatic_timezone(adb, serial, true).await?;
    }
    settings
      .update(&id, |s| s.timezone = None)
      .map_err(SettingsError::Tool)?;
    return Ok(TimezoneChange {
      timezone: None,
      applied_now: matches!(reach, Reach::Live(..)),
      launch_flags: next_flags(&id, &devices, &settings),
      message: "Cleared. The device follows the host timezone.".to_string(),
    });
  };

  let (zone, applied_now) = match reach(&id, &devices).await? {
    // Stored only once the device has confirmed it: a zone the device
    // rejected would fail again on the next command line.
    Reach::Live(adb, serial) => (locale::set_timezone(&adb, &serial, &wanted).await?, true),
    Reach::Stored => (locale::validate_timezone(&wanted)?, false),
  };
  settings
    .update(&id, |s| s.timezone = Some(zone.clone()))
    .map_err(SettingsError::Tool)?;

  Ok(TimezoneChange {
    timezone: applied_now.then(|| zone.clone()),
    applied_now,
    launch_flags: next_flags(&id, &devices, &settings),
    message: if applied_now {
      format!("The device is now on {zone}, and starts in it from now on.")
    } else {
      format!("Saved. The device starts in {zone} next time.")
    },
  })
}

// ---------------------------------------------------------------------------
// Clipboard
// ---------------------------------------------------------------------------

/// Read the device clipboard. Probes the routes, and on failure the error
/// lists the commands tried and their answers.
#[tauri::command]
pub async fn get_clipboard(id: String, devices: State<'_, DeviceStore>) -> Result<String, String> {
  let (adb, serial) = target_for(&id, &devices).await?;
  Ok(clipboard::get_clipboard(&adb, &serial).await?)
}

/// Put text on the device clipboard, if the image has a route. To type text
/// into the focused field, use `send_text`.
#[tauri::command]
pub async fn set_clipboard(
  id: String,
  text: String,
  devices: State<'_, DeviceStore>,
) -> Result<clipboard::SetClipboardReport, String> {
  let (adb, serial) = target_for(&id, &devices).await?;
  Ok(clipboard::set_clipboard(&adb, &serial, &text).await?)
}

/// Answer the "turn clipboard sync on" question.
///
/// The preference is stored, but the reply's `effective` is always false and
/// `blockedBy` says why: host and guest clipboard sharing runs over the
/// emulator's gRPC service, and this build has no gRPC client. This is not a
/// working toggle and must not be shown as one.
#[tauri::command]
pub async fn set_clipboard_sync(
  id: String,
  enabled: bool,
  devices: State<'_, DeviceStore>,
  settings: State<'_, SettingsStore>,
) -> Result<clipboard::ClipboardSyncReport, String> {
  record(&id, &devices)?;
  settings
    .update(&id, |s| s.clipboard_sync = enabled)
    .map_err(SettingsError::Tool)?;
  Ok(clipboard::sync_report(enabled))
}

// ---------------------------------------------------------------------------
// Root
// ---------------------------------------------------------------------------

/// Whether root is possible here, and whether it is in force. Answered from
/// properties plus a live `id`, so it costs no attempt.
#[tauri::command]
pub async fn root_status(
  id: String,
  devices: State<'_, DeviceStore>,
) -> Result<root_toggle::RootState, String> {
  let (adb, serial) = target_for(&id, &devices).await?;
  let is_root = root_toggle::is_root(&adb, &serial).await?;
  let properties = props::read_properties(&adb, &serial).await?;
  Ok(root_toggle::predict_root(&properties, is_root))
}

/// Restart `adbd` as root, or without it.
///
/// The reply's `isRoot` comes from asking the device `id` afterwards. The
/// adbd restart drops the port mappings and the route guards, so both are put
/// back here.
#[tauri::command]
pub async fn toggle_root(
  id: String,
  enabled: bool,
  devices: State<'_, DeviceStore>,
) -> Result<root_toggle::RootToggleReport, String> {
  let device = record(&id, &devices)?;
  let (adb, serial) = target_for(&id, &devices).await?;
  // The toggle is what the user asked for, so a mapping that cannot be read
  // or put back is reported in the message and does not stop it.
  let mappings = Mappings::capture(&adb, &serial).await;
  let mut report = root_toggle::toggle_root(&adb, &serial, enabled).await?;
  if report.reconnected {
    crate::egress::device_ready(device);
    let restored = match &mappings {
      Ok(mappings) => mappings.restore(&adb, &serial).await,
      Err(error) => Err(error.clone()),
    };
    match restored {
      Ok(0) => {}
      Ok(count) => report
        .message
        .push_str(&format!(" {count} port mappings were added again.")),
      Err(error) => report
        .message
        .push_str(&format!(" The port mappings were not put back: {error}")),
    }
  }
  Ok(report)
}

/// `adb remount`, reported as it is: on the images this app installs it
/// fails, because current adb runs `remount` on the device and the image has
/// no such binary. Start with `-writable-system` instead.
#[tauri::command]
pub async fn remount_system(id: String, devices: State<'_, DeviceStore>) -> Result<String, String> {
  let (adb, serial) = target_for(&id, &devices).await?;
  Ok(root_toggle::remount(&adb, &serial).await?)
}

/// Ask for a writable system image on the next start.
///
/// `-writable-system` is a launch flag. The writable image is a temporary copy
/// of several hundred megabytes, and the emulator deletes it when it exits.
/// Works on a stopped device too.
#[tauri::command]
pub async fn set_writable_system(
  id: String,
  enabled: bool,
  devices: State<'_, DeviceStore>,
  settings: State<'_, SettingsStore>,
) -> Result<root_toggle::WritableSystemState, String> {
  let reach = reach(&id, &devices).await?;
  settings
    .update(&id, |s| s.writable_system = enabled)
    .map_err(SettingsError::Tool)?;
  let mounts = match reach {
    Reach::Live(adb, serial) => root_toggle::read_mounts(&adb, &serial).await?,
    Reach::Stored => Vec::new(),
  };
  Ok(root_toggle::writable_system_state(enabled, &mounts))
}

// ---------------------------------------------------------------------------
// Start state
// ---------------------------------------------------------------------------

/// Keep the running device's battery, link shaping and pin as its start
/// state: the next starts begin with them.
#[tauri::command]
pub async fn save_boot_state(
  id: String,
  devices: State<'_, DeviceStore>,
  settings: State<'_, SettingsStore>,
) -> Result<StoredSettings, String> {
  let battery = crate::commands::get_battery(id.clone(), devices.clone())
    .await
    .map_err(|error| error.message)?;
  let network = crate::commands::get_network_state(id.clone(), devices.clone())
    .await
    .map_err(|error| error.message)?;
  let last = crate::widgets::geo::state().last_fix(&id);
  let state = BootState::of(battery, network, last.as_ref());
  settings
    .update(&id, |s| s.boot = state)
    .map_err(SettingsError::Tool)?;
  stored_device_settings(id, devices, settings).await
}

/// Forget the start state. The next starts begin as the image does.
#[tauri::command]
pub async fn clear_boot_state(
  id: String,
  devices: State<'_, DeviceStore>,
  settings: State<'_, SettingsStore>,
) -> Result<StoredSettings, String> {
  record(&id, &devices)?;
  settings
    .update(&id, |s| s.boot = BootState::default())
    .map_err(SettingsError::Tool)?;
  stored_device_settings(id, devices, settings).await
}

// ---------------------------------------------------------------------------
// Properties
// ---------------------------------------------------------------------------

/// Search the device's properties: one bulk `getprop`, filtered here. The
/// query matches a key or a value.
#[tauri::command]
pub async fn list_properties(
  id: String,
  query: String,
  filter: props::PropertyFilter,
  devices: State<'_, DeviceStore>,
) -> Result<props::PropertySnapshot, String> {
  let (adb, serial) = target_for(&id, &devices).await?;
  let properties = props::read_properties(&adb, &serial).await?;
  Ok(props::filter_properties(&properties, &query, filter))
}

/// Write one property, if this device allows it.
///
/// The shell user can write `debug.`, `log.tag.` and `persist.log.tag.`. A
/// root shell can try more. `ro.` is read-only for everyone.
#[tauri::command]
pub async fn set_property(
  id: String,
  key: String,
  value: String,
  devices: State<'_, DeviceStore>,
) -> Result<props::PropertyEntry, String> {
  let (adb, serial) = target_for(&id, &devices).await?;
  let root = root_toggle::is_root(&adb, &serial).await?;
  Ok(props::set_property(&adb, &serial, &key, &value, root).await?)
}

#[cfg(test)]
mod tests {
  use super::*;

  /// The frontend sends this enum, so its wire shape is part of the contract.
  #[test]
  fn a_system_locale_target_deserialises_from_the_frontends_shape() {
    let parsed: LocaleTarget =
      serde_json::from_str(r#"{"scope":"system","locale":"fr-FR"}"#).expect("parse");
    assert_eq!(
      parsed,
      LocaleTarget::System {
        locale: Some("fr-FR".to_string())
      }
    );
    let cleared: LocaleTarget =
      serde_json::from_str(r#"{"scope":"system","locale":null}"#).expect("parse");
    assert_eq!(cleared, LocaleTarget::System { locale: None });
  }

  #[test]
  fn an_app_locale_target_deserialises_with_and_without_a_locale() {
    let set: LocaleTarget =
      serde_json::from_str(r#"{"scope":"app","package":"com.foo","locale":"ja-JP"}"#)
        .expect("parse");
    assert_eq!(
      set,
      LocaleTarget::App {
        package: "com.foo".to_string(),
        locale: Some("ja-JP".to_string()),
      }
    );

    // Clearing an override is `locale: null`, and must not be a parse error.
    let cleared: LocaleTarget =
      serde_json::from_str(r#"{"scope":"app","package":"com.foo","locale":null}"#).expect("parse");
    assert_eq!(
      cleared,
      LocaleTarget::App {
        package: "com.foo".to_string(),
        locale: None,
      }
    );
  }

  #[test]
  fn an_unknown_scope_is_a_parse_error_rather_than_a_silent_default() {
    assert!(serde_json::from_str::<LocaleTarget>(r#"{"scope":"everything"}"#).is_err());
  }

  #[test]
  fn the_property_filter_round_trips_and_defaults_to_all() {
    let parsed: props::PropertyFilter = serde_json::from_str(r#""editableOnly""#).expect("parse");
    assert_eq!(parsed, props::PropertyFilter::EditableOnly);
    assert_eq!(props::PropertyFilter::default(), props::PropertyFilter::All);
  }

  #[test]
  fn a_locale_change_serialises_as_camel_case() {
    let json = serde_json::to_string(&LocaleChange {
      locale: Some("fr-FR".to_string()),
      applied_now: false,
      launch_flags: vec!["-change-locale".to_string(), "fr-FR".to_string()],
      message: "Saved.".to_string(),
    })
    .expect("serialize");
    assert!(json.contains("\"appliedNow\":false"), "{json}");
    assert!(json.contains("\"launchFlags\""), "{json}");
  }

  #[test]
  fn a_timezone_change_serialises_as_camel_case() {
    let json = serde_json::to_string(&TimezoneChange {
      timezone: Some("Europe/Paris".to_string()),
      applied_now: true,
      launch_flags: vec!["-timezone".to_string(), "Europe/Paris".to_string()],
      message: "done".to_string(),
    })
    .expect("serialize");
    assert!(json.contains("\"appliedNow\":true"), "{json}");
    assert!(json.contains("Europe/Paris"), "{json}");
  }

  fn store_with(status: DeviceStatus) -> (DeviceStore, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    store
      .insert(Device {
        id: "dev-1".to_string(),
        display_name: "Pixel 8".to_string(),
        status,
        applied_locale: Some("fr-FR".to_string()),
        ..Device::default()
      })
      .expect("insert");
    (store, dir)
  }

  /// C1: a stopped device takes launch-flag settings; it is not refused.
  #[tokio::test]
  async fn a_stopped_device_takes_settings_for_the_next_start() {
    for status in [DeviceStatus::Stopped, DeviceStatus::Error] {
      let (devices, _dir) = store_with(status);
      assert!(matches!(reach("dev-1", &devices).await, Ok(Reach::Stored)));
    }
  }

  #[tokio::test]
  async fn a_device_between_states_is_refused_with_the_reason() {
    for status in [DeviceStatus::Booting, DeviceStatus::Stopping] {
      let (devices, _dir) = store_with(status);
      let Err(error) = reach("dev-1", &devices).await else {
        panic!("{status:?} must be refused");
      };
      assert!(error.to_string().contains("Pixel 8"), "{error}");
    }
    let (devices, _dir) = store_with(DeviceStatus::Stopped);
    assert!(reach("missing", &devices).await.is_err());
  }

  /// The flags shown are the flags the next start passes: a locale the guest
  /// already took is not sent again.
  #[test]
  fn the_next_flags_skip_a_locale_the_guest_already_has() {
    let (devices, dir) = store_with(DeviceStatus::Stopped);
    let settings = SettingsStore::new(dir.path().to_path_buf());
    settings
      .update("dev-1", |s| {
        s.locale = Some("fr-FR".to_string());
        s.timezone = Some("Europe/Paris".to_string());
      })
      .expect("update");
    assert_eq!(
      next_flags("dev-1", &devices, &settings),
      vec!["-timezone", "Europe/Paris"]
    );
    settings
      .update("dev-1", |s| s.locale = Some("de-DE".to_string()))
      .expect("update");
    assert_eq!(
      next_flags("dev-1", &devices, &settings),
      vec!["-timezone", "Europe/Paris", "-change-locale", "de-DE"]
    );
  }

  /// Errors reach the frontend as strings, and they have to stay readable
  /// through the conversion or the UI shows "[object Object]".
  #[test]
  fn settings_errors_convert_to_a_readable_string() {
    let text: String = SettingsError::NotApplied {
      what: "the timezone".to_string(),
      requested: "Not/AZone".to_string(),
      observed: "Europe/Berlin".to_string(),
      hint: "Pick an IANA zone.".to_string(),
    }
    .into();
    assert!(text.contains("Not/AZone"), "{text}");
    assert!(text.contains("Europe/Berlin"), "{text}");
  }
}
