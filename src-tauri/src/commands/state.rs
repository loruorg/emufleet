//! Battery, network and cellular commands.
//!
//! The real work is in [`crate::widgets`], which knows nothing about Tauri, and
//! [`crate::console`], which knows nothing about widgets. This module resolves a
//! device id to a console target, runs a plan of verbs against it, and reads the
//! result back.
//!
//! Every command here is an `async fn`. A plain `pub fn` marked
//! `#[tauri::command]` runs inline on the IPC thread, and every one of these
//! waits on a socket — one unreachable emulator would freeze the window.
//!
//! # Set, then read
//!
//! Where the console can report a setting, the setter ends by reading it back
//! and returns what the device said. So `set_battery` does not answer with the
//! caller's own request echoed; it answers with `power display`. A command that
//! succeeded on the wire and did nothing on the device — and there are such
//! commands: see the notes on `gsm signal`'s 15-second update — is then visible
//! rather than hidden behind an optimistic UI.
//!
//! # Errors name the device and quote the tool
//!
//! A [`crate::console::ConsoleError`] carries the emulator's own words in
//! `message` and a `kind` the UI branches on. [`attempting`] prefixes that with
//! what was being done and to which device, because "failed" is not an error a
//! user can act on and "could not set Pixel 8's battery charge: KO: Usage:
//! \"capacity <percentage>\"" is.

use crate::console::{ConsoleError, ConsoleErrorKind, ConsoleReply, ConsoleTarget, Verb, pool};
use crate::device::{Device, DeviceStore};
use crate::sdk;
use crate::widgets::network::{
  self, LinkProfile, NetworkShaping, NetworkState, PROFILES, ProfileFigures,
};
use crate::widgets::power::{self, BatteryPatch, BatteryState};
use crate::widgets::radio::{
  self, CallAction, CellularRequest, RadioState, SignalStrength, SmsSent,
};
use serde::Serialize;
use tauri::State;

// ---------------------------------------------------------------------------
// Plumbing
// ---------------------------------------------------------------------------

/// A device resolved to something the console pool can reach, plus the name to
/// put in an error message.
#[derive(Debug)]
struct Reached {
  target: ConsoleTarget,
  /// The user's name for the device, not the AVD name. An error a person reads
  /// should say "Pixel 8", not "Pixel_8_API_36".
  display_name: String,
}

/// Turn a device id into something the pool can reach.
///
/// Refuses a device that is not up rather than letting the pool discover it as
/// a connection failure: "Pixel 8 is not running" is an answer a user can act
/// on, and "could not reach the console on port 0" is not.
///
/// A stopped device also has its remembered radio settings dropped here. Those
/// values are what this process last *asked* for, and a guest that has stopped
/// will boot again with whatever its image defaults to — so keeping them would
/// mean showing a user a signal strength and a phone number that no longer
/// apply to anything. This is the last place in this module that sees the
/// instance id of a device on its way down; `runtime::supervisor`'s stop path
/// is the better home for it and is in the follow-ups.
fn resolve(id: &str, devices: &DeviceStore) -> Result<Reached, ConsoleError> {
  let device: Device = devices.get(id).ok_or_else(|| {
    ConsoleError::new(
      ConsoleErrorKind::Unreachable,
      "that device is not in the catalog".to_string(),
    )
  })?;
  if !device.status.is_active() || device.port == 0 {
    radio::forget(&device.instance_id);
    return Err(ConsoleError::new(
      ConsoleErrorKind::Unreachable,
      format!("{} is not running", device.display_name),
    ));
  }
  Ok(Reached {
    display_name: device.display_name,
    target: ConsoleTarget {
      instance_id: device.instance_id,
      port: device.port,
      // The fallback transport is optional: without an SDK there is no adb, and
      // the pool then reports that instead of pretending it could retry.
      adb_path: sdk::detect_sdk().map(|sdk| sdk::get_adb_path(&sdk)),
    },
  })
}

/// Wrap a failure in what was being attempted, on which device.
///
/// The emulator's own text is kept verbatim at the end, because it is often the
/// most useful part — `KO: invalid RSSI - must be 0..31 or 99` says more than
/// any sentence this crate could write around it.
fn attempting(action: &str, device: &str, error: ConsoleError) -> ConsoleError {
  ConsoleError::new(
    error.kind,
    format!("could not {action} on {device}: {}", error.message),
  )
}

/// A validation failure, phrased the same way as a console failure so the UI has
/// one error shape to render.
fn invalid(action: &str, device: &str, reason: String) -> ConsoleError {
  ConsoleError::new(
    ConsoleErrorKind::Invalid,
    format!("could not {action} on {device}: {reason}"),
  )
}

/// Run one verb, refusing it up front when this emulator build has no such
/// command so the caller gets a sentence naming the missing verb rather than a
/// bare `KO:`.
async fn send(reached: &Reached, verb: &Verb, action: &str) -> Result<ConsoleReply, ConsoleError> {
  let pool = pool();
  if let Some(refusal) = pool.capabilities(&reached.target).await.refusal(verb) {
    return Err(ConsoleError::new(
      ConsoleErrorKind::Unsupported,
      format!("could not {action} on {}: {refusal}", reached.display_name),
    ));
  }
  pool
    .execute(&reached.target, verb)
    .await
    .map_err(|error| attempting(action, &reached.display_name, error))
}

/// Run a plan of verbs in order, stopping at the first refusal.
///
/// Stopping matters. These plans are sequences whose later commands depend on
/// the earlier ones landing — `power capacity` after `power present`, `gsm
/// signal` after `gsm voice` — so pressing on after a failure would leave the
/// device in a state that is neither the old one nor the requested one, and
/// report success for it.
async fn send_all(reached: &Reached, verbs: &[Verb], action: &str) -> Result<(), ConsoleError> {
  for verb in verbs {
    send(reached, verb, action).await?;
  }
  Ok(())
}

// ---------------------------------------------------------------------------
// Battery
// ---------------------------------------------------------------------------

/// Read a device's battery and charger state.
///
/// Fully read back: `power display` reports all five fields.
#[tauri::command]
pub async fn get_battery(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<BatteryState, ConsoleError> {
  let reached = resolve(&device_id, &devices)?;
  read_battery(&reached).await
}

async fn read_battery(reached: &Reached) -> Result<BatteryState, ConsoleError> {
  let action = "read the battery";
  let reply = send(reached, &Verb::PowerDisplay, action).await?;
  power::parse_power_display(&reply.lines)
    .map_err(|reason| invalid(action, &reached.display_name, reason))
}

/// Change part of a device's battery state, then report what the device says.
///
/// Takes a patch rather than a whole state so moving one slider sends one
/// command. See [`BatteryPatch`] for why re-sending the untouched fields is not
/// equivalent.
#[tauri::command]
pub async fn set_battery(
  device_id: String,
  battery: BatteryPatch,
  devices: State<'_, DeviceStore>,
) -> Result<BatteryState, ConsoleError> {
  let reached = resolve(&device_id, &devices)?;
  let action = "change the battery";
  if battery.is_empty() {
    return Err(invalid(
      action,
      &reached.display_name,
      "no battery setting was given to change".to_string(),
    ));
  }
  battery
    .validate()
    .map_err(|reason| invalid(action, &reached.display_name, reason))?;
  send_all(&reached, &battery.to_verbs(), action).await?;
  read_battery(&reached).await
}

// ---------------------------------------------------------------------------
// Network
// ---------------------------------------------------------------------------

/// Read a device's current link shaping.
///
/// Fully read back: `network status` reports both rates and both latencies, and
/// [`NetworkState::profile`] names the profile when all four match one.
#[tauri::command]
pub async fn get_network_state(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<NetworkState, ConsoleError> {
  let reached = resolve(&device_id, &devices)?;
  read_network(&reached).await
}

async fn read_network(reached: &Reached) -> Result<NetworkState, ConsoleError> {
  let action = "read the network settings";
  let reply = send(reached, &Verb::NetworkStatus, action).await?;
  network::parse_network_status(&reply.lines)
    .map(|state| state.named_for(&reached.target.instance_id))
    .map_err(|reason| invalid(action, &reached.display_name, reason))
}

/// Apply link shaping, then report what the device says.
///
/// Either half may be left out, so a caller can change latency without
/// disturbing bandwidth.
#[tauri::command]
pub async fn set_network_profile(
  device_id: String,
  shaping: NetworkShaping,
  devices: State<'_, DeviceStore>,
) -> Result<NetworkState, ConsoleError> {
  let reached = resolve(&device_id, &devices)?;
  let action = "change the network settings";
  if shaping.is_empty() {
    return Err(invalid(
      action,
      &reached.display_name,
      "no speed or latency was given to change".to_string(),
    ));
  }
  shaping
    .validate()
    .map_err(|reason| invalid(action, &reached.display_name, reason))?;
  send_all(&reached, &shaping.to_verbs(), action).await?;
  network::remember(&reached.target.instance_id, &shaping);
  read_network(&reached).await
}

/// One entry in the profile picker.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkProfileInfo {
  pub profile: LinkProfile,
  /// The emulator's own label for it, e.g. `UMTS/3G`.
  pub label: &'static str,
  pub upload_bits_per_second: u64,
  pub download_bits_per_second: u64,
  pub min_latency_ms: u32,
  pub max_latency_ms: u32,
  /// The `-netspeed`/`-netdelay` pair that gives a device this shaping from its
  /// first packet, rather than only after boot.
  pub launch_flags: Vec<String>,
}

impl From<&'static ProfileFigures> for NetworkProfileInfo {
  fn from(row: &'static ProfileFigures) -> Self {
    Self {
      profile: row.profile,
      label: row.label,
      upload_bits_per_second: row.upload_bits_per_second,
      download_bits_per_second: row.download_bits_per_second,
      min_latency_ms: row.min_latency_ms,
      max_latency_ms: row.max_latency_ms,
      launch_flags: NetworkShaping::from_profile(row.profile).launch_flags(),
    }
  }
}

/// The named link profiles and the figures each one applies.
///
/// Needs no device: the table is the emulator's, measured once and compiled in,
/// so a picker can render real numbers before anything is running.
#[tauri::command]
pub async fn list_network_profiles() -> Result<Vec<NetworkProfileInfo>, ConsoleError> {
  Ok(PROFILES.iter().map(NetworkProfileInfo::from).collect())
}

// ---------------------------------------------------------------------------
// Cellular
// ---------------------------------------------------------------------------

/// Read a device's radio state.
///
/// Only [`RadioState::registration`] comes from the device; the rest is what
/// this process last asked for and could not confirm. See [`crate::widgets`]
/// for the measurements behind that split.
#[tauri::command]
pub async fn get_cellular_state(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<RadioState, ConsoleError> {
  let reached = resolve(&device_id, &devices)?;
  read_radio(&reached).await
}

async fn read_radio(reached: &Reached) -> Result<RadioState, ConsoleError> {
  let action = "read the network registration";
  let reply = send(reached, &Verb::GsmStatus, action).await?;
  let registration = radio::parse_gsm_status(&reply.lines)
    .map_err(|reason| invalid(action, &reached.display_name, reason))?;
  Ok(RadioState {
    registration,
    requested: radio::recall(&reached.target.instance_id),
  })
}

/// Change registration, meterness or signal, then report what the device says.
#[tauri::command]
pub async fn set_cellular_state(
  device_id: String,
  cellular: CellularRequest,
  devices: State<'_, DeviceStore>,
) -> Result<RadioState, ConsoleError> {
  let reached = resolve(&device_id, &devices)?;
  let action = "change the mobile network";
  if cellular.is_empty() {
    return Err(invalid(
      action,
      &reached.display_name,
      "no mobile network setting was given to change".to_string(),
    ));
  }
  cellular
    .validate()
    .map_err(|reason| invalid(action, &reached.display_name, reason))?;
  send_all(&reached, &cellular.to_verbs(), action).await?;
  // Only recorded once the console accepted it, so a refused command does not
  // leave the UI showing a value the device never took.
  if cellular.metered.is_some() || cellular.signal.is_some() {
    radio::remember(&reached.target.instance_id, |state| {
      if let Some(metered) = cellular.metered {
        state.metered = Some(metered);
      }
      if let Some(signal) = cellular.signal {
        state.signal = Some(signal);
      }
    });
  }
  read_radio(&reached).await
}

/// Set the reported signal strength.
///
/// Split out from [`set_cellular_state`] because it is the control a UI puts on
/// a slider and fires repeatedly, and it should not have to build a whole
/// request to do it.
///
/// The guest sees the change on its **next 15-second radio update**, not
/// immediately — the emulator's own help says `changes the reported strength
/// and error rate on next (15s) update`. The returned state will therefore not
/// reflect it yet, and that is the device, not a failure.
#[tauri::command]
pub async fn set_signal(
  device_id: String,
  signal: SignalStrength,
  devices: State<'_, DeviceStore>,
) -> Result<RadioState, ConsoleError> {
  let reached = resolve(&device_id, &devices)?;
  let action = "change the signal strength";
  signal
    .validate()
    .map_err(|reason| invalid(action, &reached.display_name, reason))?;
  let request = CellularRequest {
    signal: Some(signal),
    ..CellularRequest::default()
  };
  send_all(&reached, &request.to_verbs(), action).await?;
  radio::remember(&reached.target.instance_id, |state| {
    state.signal = Some(signal);
  });
  read_radio(&reached).await
}

// ---------------------------------------------------------------------------
// Messaging and calls
// ---------------------------------------------------------------------------

/// Deliver an inbound SMS to a device.
///
/// The body is escaped by [`radio::encode_sms_text`], which is not optional:
/// a raw newline in the text splits the console line and runs the remainder as
/// a command, and raw emoji arrive corrupted. The returned [`SmsSent`] carries
/// exactly what went on the wire.
#[tauri::command]
pub async fn send_sms(
  device_id: String,
  number: String,
  message: String,
  devices: State<'_, DeviceStore>,
) -> Result<SmsSent, ConsoleError> {
  let reached = resolve(&device_id, &devices)?;
  let action = "send the message";
  let (verb, sent) = radio::sms_verb(&number, &message)
    .map_err(|reason| invalid(action, &reached.display_name, reason))?;
  send(&reached, &verb, action).await?;
  Ok(sent)
}

/// Ring a device from a number.
#[tauri::command]
pub async fn place_call(
  device_id: String,
  number: String,
  devices: State<'_, DeviceStore>,
) -> Result<(), ConsoleError> {
  let reached = resolve(&device_id, &devices)?;
  let action = "place the call";
  radio::validate_phone_number(&number)
    .map_err(|reason| invalid(action, &reached.display_name, reason))?;
  send(
    &reached,
    &Verb::GsmCall {
      number: number.trim().to_string(),
    },
    action,
  )
  .await?;
  Ok(())
}

/// End an inbound or outbound call.
#[tauri::command]
pub async fn end_call(
  device_id: String,
  number: String,
  devices: State<'_, DeviceStore>,
) -> Result<(), ConsoleError> {
  let reached = resolve(&device_id, &devices)?;
  let action = "end the call";
  radio::validate_phone_number(&number)
    .map_err(|reason| invalid(action, &reached.display_name, reason))?;
  send(
    &reached,
    &Verb::GsmCancel {
      number: number.trim().to_string(),
    },
    action,
  )
  .await?;
  Ok(())
}

/// Accept, hold or busy-out an existing call.
#[tauri::command]
pub async fn respond_to_call(
  device_id: String,
  number: String,
  action: CallAction,
  devices: State<'_, DeviceStore>,
) -> Result<(), ConsoleError> {
  let reached = resolve(&device_id, &devices)?;
  let label = match action {
    CallAction::Accept => "answer the call",
    CallAction::Busy => "mark the call busy",
    CallAction::Hold => "hold the call",
  };
  radio::validate_phone_number(&number)
    .map_err(|reason| invalid(label, &reached.display_name, reason))?;
  send(&reached, &action.to_verb(number.trim().to_string()), label).await?;
  Ok(())
}

/// Set the device's own phone number.
///
/// There is no console read path for it, so the value is recorded as requested
/// and reported through [`RadioState::requested`].
#[tauri::command]
pub async fn set_phone_number(
  device_id: String,
  number: String,
  devices: State<'_, DeviceStore>,
) -> Result<RadioState, ConsoleError> {
  let reached = resolve(&device_id, &devices)?;
  let action = "set the phone number";
  radio::validate_phone_number(&number)
    .map_err(|reason| invalid(action, &reached.display_name, reason))?;
  let number = number.trim().to_string();
  send(
    &reached,
    &Verb::PhoneNumber {
      number: number.clone(),
    },
    action,
  )
  .await?;
  radio::remember(&reached.target.instance_id, |state| {
    state.phone_number = Some(number.clone());
  });
  read_radio(&reached).await
}

#[cfg(test)]
mod tests {
  use super::{NetworkProfileInfo, attempting, invalid, resolve};
  use crate::console::{ConsoleError, ConsoleErrorKind};
  use crate::device::{Device, DeviceStatus, DeviceStore};
  use crate::widgets::network::{LinkProfile, PROFILES};

  fn store_with(device: Device) -> (DeviceStore, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    store.insert(device).expect("insert");
    (store, dir)
  }

  fn running() -> Device {
    Device {
      id: "dev-1".to_string(),
      display_name: "Pixel 8".to_string(),
      avd_name: "Pixel_8".to_string(),
      instance_id: "Pixel_8#1".to_string(),
      status: DeviceStatus::Running,
      port: 5554,
      ..Device::default()
    }
  }

  #[test]
  fn a_running_device_resolves_to_its_instance_port_and_display_name() {
    let (store, _dir) = store_with(running());
    let reached = resolve("dev-1", &store).expect("resolve");
    assert_eq!(reached.target.instance_id, "Pixel_8#1");
    assert_eq!(reached.target.port, 5554);
    assert_eq!(reached.display_name, "Pixel 8");
  }

  #[test]
  fn an_unknown_device_is_refused() {
    let (store, _dir) = store_with(running());
    let error = resolve("nope", &store).expect_err("unknown");
    assert_eq!(error.kind, ConsoleErrorKind::Unreachable);
  }

  #[test]
  fn a_stopped_device_is_refused_by_name_not_by_port_zero() {
    let (store, _dir) = store_with(Device {
      status: DeviceStatus::Stopped,
      port: 0,
      ..running()
    });
    let error = resolve("dev-1", &store).expect_err("stopped");
    assert_eq!(error.kind, ConsoleErrorKind::Unreachable);
    assert!(error.message.contains("Pixel 8"), "{}", error.message);
  }

  /// A record left `Running` by a crashed session can still carry a zero port.
  #[test]
  fn a_running_record_with_no_port_is_refused() {
    let (store, _dir) = store_with(Device {
      port: 0,
      ..running()
    });
    assert!(resolve("dev-1", &store).is_err());
  }

  /// A booting device already owns its console port and answers on it.
  #[test]
  fn a_booting_device_is_reachable() {
    let (store, _dir) = store_with(Device {
      status: DeviceStatus::Booting,
      ..running()
    });
    assert!(resolve("dev-1", &store).is_ok());
  }

  /// The error contract: what was attempted, on which device, and the tool's
  /// own words, in that order and all present.
  #[test]
  fn an_error_names_the_attempt_the_device_and_the_emulators_own_words() {
    let error = attempting(
      "change the battery",
      "Pixel 8",
      ConsoleError::new(
        ConsoleErrorKind::Refused,
        "KO: Usage: \"capacity <percentage>\"",
      ),
    );
    assert!(error.message.contains("change the battery"), "{error}");
    assert!(error.message.contains("Pixel 8"), "{error}");
    assert!(error.message.contains("capacity <percentage>"), "{error}");
    // The kind survives, so the UI can still branch on it.
    assert_eq!(error.kind, ConsoleErrorKind::Refused);
  }

  #[test]
  fn a_validation_failure_reads_the_same_way_as_a_console_failure() {
    let error = invalid(
      "change the signal strength",
      "Pixel 8",
      "signal level must be between 0 and 4, not 9".to_string(),
    );
    assert_eq!(error.kind, ConsoleErrorKind::Invalid);
    assert!(
      error.message.contains("change the signal strength"),
      "{error}"
    );
    assert!(error.message.contains("Pixel 8"), "{error}");
    assert!(error.message.contains("not 9"), "{error}");
  }

  #[test]
  fn the_profile_list_carries_every_row_with_its_launch_flags() {
    let listed: Vec<NetworkProfileInfo> = PROFILES.iter().map(NetworkProfileInfo::from).collect();
    assert_eq!(listed.len(), PROFILES.len());
    let lte = listed
      .iter()
      .find(|row| row.profile == LinkProfile::Lte)
      .expect("lte");
    assert_eq!(lte.label, "LTE");
    assert_eq!(lte.download_bits_per_second, 173_000_000);
    assert_eq!(
      lte.launch_flags,
      vec!["-netspeed", "lte", "-netdelay", "lte"]
    );

    let unlimited = listed
      .iter()
      .find(|row| row.profile == LinkProfile::Unlimited)
      .expect("unlimited");
    assert_eq!(
      unlimited.launch_flags,
      vec!["-netspeed", "full", "-netdelay", "none"],
      "the two flags take different words for 'no shaping'"
    );
  }

  #[test]
  fn the_profile_list_serialises_with_camel_case_keys_the_frontend_expects() {
    let listed: Vec<NetworkProfileInfo> = PROFILES.iter().map(NetworkProfileInfo::from).collect();
    let json = serde_json::to_string(&listed).expect("serialize");
    assert!(json.contains("\"downloadBitsPerSecond\""), "{json}");
    assert!(json.contains("\"launchFlags\""), "{json}");
    assert!(json.contains("\"5g\""), "{json}");
  }
}
