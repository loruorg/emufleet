use crate::store::atomic_json::{self, Load};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Debug, Default, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeviceStatus {
  #[default]
  Stopped,
  Booting,
  Running,
  /// A stop is in progress: the emulator was told to quit and is saving.
  Stopping,
  /// The emulator process is alive, but the device did not pass its checks in
  /// time. It moves to `Running` when the checks pass.
  NotResponding,
  Error,
}

impl DeviceStatus {
  /// True while the device is supposed to own a console port and a process.
  pub fn is_active(self) -> bool {
    matches!(
      self,
      Self::Booting | Self::Running | Self::Stopping | Self::NotResponding
    )
  }
}

fn sound_default() -> bool {
  true
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct Device {
  pub id: String,
  pub display_name: String,
  pub avd_name: String,
  pub preset_id: String,
  /// Android API level. `u16` rather than `u8` because the SDK layer is
  /// growing support for the 36.1 / 37.x line and a schema change is cheap now
  /// and expensive once people have real fleets on disk.
  pub api_level: u16,
  pub abi: String,
  pub tag: String,
  pub status: DeviceStatus,
  /// Emulator console port, or 0 when the device is not running. Always
  /// released back to the pool when the status leaves `Booting`/`Running`.
  pub port: u16,
  pub created_at: String,
  /// Stable key for the running process, passed to the emulator as `-id` and
  /// used as the key of `EmulatorStore::processes`. Keying that map on
  /// `avd_name` was a latent overwrite bug the moment wave 2 lets one AVD run
  /// more than one instance.
  ///
  /// Defaulted for records written before this field existed;
  /// [`DeviceStore::new`] backfills them on load.
  #[serde(default)]
  pub instance_id: String,
  /// Why the device is in [`DeviceStatus::Error`] or
  /// [`DeviceStatus::NotResponding`]. `None` in every other state.
  #[serde(default)]
  pub error_message: Option<String>,
  /// RFC 3339 instant the current boot attempt started. This is what makes the
  /// boot deadline enforceable; without it a failed start pinned the device in
  /// `Booting` forever and the UI disabled Delete for good.
  #[serde(default)]
  pub boot_started_at: Option<String>,
  /// How this device boots: cold, from Quick Boot, or from a named snapshot.
  /// Defaulted, so an existing `devices.json` keeps the cold-boot behaviour the
  /// hard-coded emulator flags used to give every device.
  #[serde(default)]
  pub boot_policy: crate::snapshot::BootPolicy,
  /// Armed by `wipe_device`. The next launch adds `-wipe-data` and clears it.
  #[serde(default)]
  pub pending_wipe: bool,
  /// True while the device's own emulator runs read-only, so fan-out
  /// instances can run beside it. The emulator disables every snapshot command
  /// under `-read-only`. Cleared when the device stops.
  #[serde(default)]
  pub read_only: bool,
  /// Host sound output. Off adds `-no-audio`, which also closes the
  /// microphone.
  #[serde(default = "sound_default")]
  pub sound: bool,
  /// Host microphone. Written to `hw.audioInput` before each start.
  #[serde(default)]
  pub microphone: bool,
  /// The locale the guest took from the last `-change-locale`. The flag is
  /// sent again only when the wanted locale is different, because it restarts
  /// the framework and stops a Quick Boot.
  #[serde(default)]
  pub applied_locale: Option<String>,
}

impl Default for Device {
  fn default() -> Self {
    Self {
      id: String::new(),
      display_name: String::new(),
      avd_name: String::new(),
      preset_id: String::new(),
      api_level: 0,
      abi: String::new(),
      tag: String::new(),
      status: DeviceStatus::Stopped,
      port: 0,
      created_at: String::new(),
      instance_id: String::new(),
      error_message: None,
      boot_started_at: None,
      boot_policy: crate::snapshot::BootPolicy::ColdBoot,
      pending_wipe: false,
      read_only: false,
      sound: true,
      microphone: false,
      applied_locale: None,
    }
  }
}

impl Device {
  /// API level narrowed for the AVD and fingerprint layers, which still take a
  /// `u8`. Saturating rather than wrapping: no Android API level is anywhere
  /// near 255, and a wrap would silently generate the wrong fingerprint.
  pub fn api_level_u8(&self) -> u8 {
    u8::try_from(self.api_level).unwrap_or(u8::MAX)
  }
}

/// The device catalog, persisted to `devices.json`.
///
/// Every mutation is one transaction: the in-memory map and the file are
/// updated under a single lock, so a crash can never persist a status from one
/// change and a port from another. The previous code wrote the whole file twice
/// for a single start (once for the status, once for the port), which left a
/// window where a device was recorded as `booting` on its *previous* port —
/// exactly the stale port that `stop_device` then used to kill a stranger.
pub struct DeviceStore {
  pub devices: Mutex<HashMap<String, Device>>,
  pub devices_dir: PathBuf,
  pub data_path: PathBuf,
  /// Set when the catalog could not be read cleanly. Surfaced to the UI rather
  /// than swallowed.
  load_warning: Option<String>,
}

impl DeviceStore {
  pub fn new(devices_dir: PathBuf) -> Self {
    std::fs::create_dir_all(&devices_dir).ok();
    let data_path = devices_dir.join("devices.json");

    let load: Load<HashMap<String, Device>> =
      atomic_json::load_json(&data_path, &atomic_json::now_stamp());
    let (loaded, warning) = load.into_parts();
    let mut devices = loaded.unwrap_or_default();
    let warning = warning.map(|w| format!("devices.json {w}"));
    if let Some(warning) = &warning {
      log::error!("{warning}");
    }

    // Records written before `instance_id` existed get one now, so the process
    // map has a unique key for them from the very first start.
    if backfill_instance_ids(&mut devices) > 0
      && let Err(e) = atomic_json::write_json(&data_path, &devices)
    {
      log::error!("could not persist the instance-id backfill: {e}");
    }

    Self {
      load_warning: warning,
      devices: Mutex::new(devices),
      devices_dir,
      data_path,
    }
  }

  /// A human-readable warning about the last load, if it was not clean.
  pub fn load_warning(&self) -> Option<String> {
    self.load_warning.clone()
  }

  pub fn list(&self) -> Vec<Device> {
    self
      .devices
      .lock()
      .map(|m| m.values().cloned().collect())
      .unwrap_or_default()
  }

  pub fn get(&self, id: &str) -> Option<Device> {
    self.devices.lock().ok().and_then(|m| m.get(id).cloned())
  }

  pub fn insert(&self, device: Device) -> Result<(), String> {
    let mut map = self
      .devices
      .lock()
      .map_err(|e| format!("device lock: {e}"))?;
    map.insert(device.id.clone(), device);
    atomic_json::write_json(&self.data_path, &*map)
  }

  /// Where a record's on-disk AVD lives: the devices directory and the AVD
  /// name. `None` when there is no such record.
  ///
  /// Exposed so a command can hand the (slow, recursive) unlink to a blocking
  /// worker without holding a `State` reference across the `.await`.
  pub fn avd_files(&self, id: &str) -> Option<(PathBuf, String)> {
    self
      .get(id)
      .map(|device| (self.devices_dir.clone(), device.avd_name))
  }

  /// Drop the record only. The on-disk AVD must already be gone.
  ///
  /// The order matters and belongs to the caller, which runs the (slow,
  /// recursive) unlink on a blocking worker: the AVD files go first, and this
  /// runs only if that succeeded. Dropping the record while `remove_dir_all`
  /// failed — routine on Windows while the AVD is open — left gigabytes on disk
  /// that the app no longer had a record to retry from, and reported success.
  pub fn forget(&self, id: &str) -> Result<(), String> {
    let mut map = self
      .devices
      .lock()
      .map_err(|e| format!("device lock: {e}"))?;
    map.remove(id);
    atomic_json::write_json(&self.data_path, &*map)
  }

  /// The single mutation primitive: take the lock, change one record, persist
  /// the whole catalog, release. `Ok(false)` means there is no such device.
  pub fn mutate(&self, id: &str, change: impl FnOnce(&mut Device)) -> Result<bool, String> {
    self.mutate_if(id, |_| true, change)
  }

  /// Compare-and-set. `guard` is re-checked under the same lock that persists,
  /// so a decision computed from a snapshot cannot overwrite a record that has
  /// moved on since. `Ok(false)` means the record is gone or no longer matches.
  ///
  /// The watcher needs this: a tick snapshots the fleet, spends up to eight
  /// seconds per device inside `adb`, and then writes. Without the re-check
  /// that write lands on whatever the record has become in the meantime — a
  /// device the user stopped is flipped back to `Error`, and its console port,
  /// long since handed to another device, is "released" out from under it.
  pub fn mutate_if(
    &self,
    id: &str,
    guard: impl FnOnce(&Device) -> bool,
    change: impl FnOnce(&mut Device),
  ) -> Result<bool, String> {
    let mut map = self
      .devices
      .lock()
      .map_err(|e| format!("device lock: {e}"))?;
    let Some(device) = map.get_mut(id) else {
      return Ok(false);
    };
    if !guard(device) {
      return Ok(false);
    }
    change(device);
    atomic_json::write_json(&self.data_path, &*map)?;
    Ok(true)
  }

  /// Record a start: status, port, instance id, boot clock and whether it
  /// runs read-only, in one write.
  pub fn mark_booting(
    &self,
    id: &str,
    port: u16,
    instance_id: &str,
    started_at: String,
    read_only: bool,
  ) -> Result<bool, String> {
    self.mutate(id, |device| {
      device.status = DeviceStatus::Booting;
      device.port = port;
      device.instance_id = instance_id.to_string();
      device.boot_started_at = Some(started_at);
      device.error_message = None;
      device.read_only = read_only;
    })
  }

  /// Record a stop. The port goes back to 0 so no later call can aim `emu kill`
  /// at whatever has since taken it.
  pub fn mark_stopped(&self, id: &str) -> Result<bool, String> {
    self.mutate(id, set_stopped)
  }

  /// Record that a stop has begun. Keeps the port: the emulator still owns
  /// it until it exits.
  pub fn mark_stopping(&self, id: &str) -> Result<bool, String> {
    self.mutate_if(id, |device| device.status.is_active(), set_stopping)
  }

  /// Record a guest reboot: back to `Booting` with a new boot clock, on the
  /// same port and instance.
  pub fn mark_restarting(&self, id: &str, started_at: String) -> Result<bool, String> {
    self.mutate_if(
      id,
      |device| device.status.is_active() && device.status != DeviceStatus::Stopping,
      |device| set_booting_again(device, started_at),
    )
  }

  /// Adopt an emulator found running at launch: keep the port, restate the
  /// status, restart the boot clock.
  pub fn mark_adopted(
    &self,
    id: &str,
    port: u16,
    status: DeviceStatus,
    started_at: String,
  ) -> Result<bool, String> {
    self.mutate(id, |device| {
      device.status = status;
      device.port = port;
      device.error_message = None;
      device.boot_started_at = match status {
        DeviceStatus::Booting => Some(started_at),
        _ => None,
      };
    })
  }
}

/// The field changes each transition makes, as free functions.
///
/// Shared by the plain and the guarded (`mutate_if`) paths so the two can never
/// disagree about what "stopped" means.
pub fn set_running(device: &mut Device) {
  device.status = DeviceStatus::Running;
  device.error_message = None;
}

pub fn set_stopped(device: &mut Device) {
  device.status = DeviceStatus::Stopped;
  device.port = 0;
  device.boot_started_at = None;
  device.error_message = None;
  // Read-only is how one run was started, not what the device is.
  device.read_only = false;
}

pub fn set_stopping(device: &mut Device) {
  device.status = DeviceStatus::Stopping;
  device.error_message = None;
}

/// The guest restarts on the same emulator: same port, same instance, a new
/// boot clock.
pub fn set_booting_again(device: &mut Device, started_at: String) {
  device.status = DeviceStatus::Booting;
  device.boot_started_at = Some(started_at);
  device.error_message = None;
}

/// The emulator is alive and keeps its port; the reason is shown.
pub fn set_not_responding(device: &mut Device, message: String) {
  device.status = DeviceStatus::NotResponding;
  device.error_message = Some(message);
}

pub fn set_error(device: &mut Device, message: String) {
  device.status = DeviceStatus::Error;
  device.port = 0;
  device.boot_started_at = None;
  device.error_message = Some(message);
  device.read_only = false;
}

/// Give every record without an `instance_id` a fresh one. Returns how many
/// were changed so the caller knows whether to write.
fn backfill_instance_ids(devices: &mut HashMap<String, Device>) -> usize {
  let mut changed = 0;
  for device in devices.values_mut() {
    if device.instance_id.is_empty() {
      device.instance_id = new_instance_id();
      changed += 1;
    }
  }
  changed
}

/// A fresh process key. Also the value passed to the emulator's `-id` flag, so
/// it stays plain ASCII.
pub fn new_instance_id() -> String {
  uuid::Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
  use super::{Device, DeviceStatus, DeviceStore, backfill_instance_ids};
  use crate::sdk::api_level::ApiLevel;
  use std::collections::HashMap;
  use tempfile::TempDir;

  /// What `delete_device` does, in the order it does it: the AVD files first,
  /// the record only once they are gone.
  fn delete_like_the_command(store: &DeviceStore, id: &str) -> Result<(), String> {
    let Some((devices_dir, avd_name)) = store.avd_files(id) else {
      return Ok(());
    };
    crate::avd_manager::delete_avd_files(&devices_dir, &avd_name)?;
    store.forget(id)
  }

  fn make_device(id: &str) -> Device {
    Device {
      id: id.to_string(),
      display_name: format!("Test {id}"),
      avd_name: format!("emufleet_{id}"),
      preset_id: "google-pixel-8-2023".to_string(),
      api_level: 34,
      abi: "x86_64".to_string(),
      tag: "google_apis".to_string(),
      status: DeviceStatus::Stopped,
      port: 0,
      created_at: "2026-05-18T00:00:00Z".to_string(),
      instance_id: format!("instance-{id}"),
      error_message: None,
      boot_started_at: None,
      boot_policy: crate::snapshot::BootPolicy::ColdBoot,
      pending_wipe: false,
      read_only: false,
      sound: true,
      microphone: false,
      applied_locale: None,
    }
  }

  /// The exact shape of a `devices.json` written by the shipped build, taken
  /// from a live install. None of the fields added since exist in it.
  const LEGACY_DEVICES_JSON: &str = r#"{
  "f580b240-c0a1-4867-8262-8f64082d87e6": {
    "id": "f580b240-c0a1-4867-8262-8f64082d87e6",
    "display_name": "My Google 10",
    "avd_name": "voidhum_f580b240-c0a1-4867-8262-8f64082d87e6",
    "preset_id": "google-pixel-10-2025",
    "api_level": 34,
    "abi": "arm64-v8a",
    "tag": "google_apis",
    "status": "stopped",
    "port": 5574,
    "created_at": "2026-07-19T06:27:31.494135+00:00"
  },
  "431b41c0-9440-41f0-b318-995d42f37341": {
    "id": "431b41c0-9440-41f0-b318-995d42f37341",
    "display_name": "Pixel",
    "avd_name": "voidhum_431b41c0-9440-41f0-b318-995d42f37341",
    "preset_id": "google-pixel-10-2025",
    "api_level": 34,
    "abi": "arm64-v8a",
    "tag": "google_apis",
    "status": "stopped",
    "port": 5576,
    "created_at": "2026-06-09T15:27:36.244702+00:00"
  }
}"#;

  #[test]
  fn empty_store_lists_nothing() {
    let dir = TempDir::new().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    assert!(store.list().is_empty());
    assert!(store.get("nope").is_none());
    assert!(store.load_warning().is_none());
  }

  #[test]
  fn insert_and_get_round_trips() {
    let dir = TempDir::new().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    store.insert(make_device("a")).expect("insert");
    let got = store.get("a").expect("device a exists");
    assert_eq!(got.display_name, "Test a");
    assert_eq!(store.list().len(), 1);
  }

  #[test]
  fn store_persists_across_reloads() {
    let dir = TempDir::new().expect("tempdir");
    {
      let store = DeviceStore::new(dir.path().to_path_buf());
      store.insert(make_device("a")).expect("insert");
      store.insert(make_device("b")).expect("insert");
    }
    let reloaded = DeviceStore::new(dir.path().to_path_buf());
    assert_eq!(reloaded.list().len(), 2);
    assert!(reloaded.get("a").is_some());
    assert!(reloaded.get("b").is_some());
  }

  #[test]
  fn a_devices_json_from_the_shipped_build_still_loads() {
    let dir = TempDir::new().expect("tempdir");
    std::fs::write(dir.path().join("devices.json"), LEGACY_DEVICES_JSON).expect("write fixture");

    let store = DeviceStore::new(dir.path().to_path_buf());
    assert!(
      store.load_warning().is_none(),
      "the legacy shape must parse cleanly: {:?}",
      store.load_warning()
    );
    assert_eq!(store.list().len(), 2);

    let device = store
      .get("f580b240-c0a1-4867-8262-8f64082d87e6")
      .expect("legacy device");
    assert_eq!(device.display_name, "My Google 10");
    assert_eq!(device.api_level, 34, "u8 values widen into u16");
    assert_eq!(device.port, 5574);
    assert_eq!(device.status, DeviceStatus::Stopped);
    assert_eq!(device.error_message, None);
    assert_eq!(device.boot_started_at, None);
    assert!(
      !device.instance_id.is_empty(),
      "a missing instance_id is backfilled on load"
    );

    // The boot fields did not exist when this file was written. A record with
    // no `boot_policy` must come back cold-booting, because that is exactly
    // what the hard-coded `-no-snapshot-save` / `-no-snapshot-load` pair in
    // `emulator.rs` used to give every device. Anything else would silently
    // change how an existing fleet starts.
    assert_eq!(
      device.boot_policy,
      crate::snapshot::BootPolicy::ColdBoot,
      "a record with no boot_policy must keep the old cold-boot behaviour"
    );
    assert!(!device.pending_wipe, "no record is armed to wipe on load");
    assert!(!device.read_only, "an existing device is writable");
    assert_eq!(
      crate::snapshot::LaunchPlan::new(&device.boot_policy, device.read_only, device.pending_wipe)
        .args(),
      ["-no-snapshot-load", "-no-snapshot-save"],
      "the flags a legacy record produces are the ones emulator.rs hard-coded"
    );
  }

  /// A record written by *this* build carries the three boot fields, and they
  /// survive the round trip. The legacy test proves the defaults; this one
  /// proves a real value is not silently dropped on the way to disk.
  #[test]
  fn a_boot_policy_survives_a_store_reload() {
    let dir = TempDir::new().expect("tempdir");
    {
      let store = DeviceStore::new(dir.path().to_path_buf());
      let mut device = make_device("a");
      device.boot_policy = crate::snapshot::BootPolicy::NamedSnapshot {
        name: "signed-in".to_string(),
      };
      device.pending_wipe = true;
      device.read_only = true;
      store.insert(device).expect("insert");
    }
    let reloaded = DeviceStore::new(dir.path().to_path_buf());
    let device = reloaded.get("a").expect("device a exists");
    assert_eq!(
      device.boot_policy,
      crate::snapshot::BootPolicy::NamedSnapshot {
        name: "signed-in".to_string()
      }
    );
    assert!(device.pending_wipe);
    assert!(device.read_only);
  }

  /// The SDK layer models an API level as [`ApiLevel`], which is richer than a
  /// number (`36.1`, `35-ext15`, `CANARY`). A `Device` records a plain integer.
  /// The two only stay compatible because `ApiLevel` serialises a plain
  /// integer as a JSON *number*: an image whose level is integral produces
  /// exactly the scalar a `Device` record can hold, and the richer forms
  /// produce a string that would loudly fail to deserialise rather than
  /// silently truncate.
  #[test]
  fn an_integer_api_level_is_the_same_scalar_on_both_sides() {
    let level = ApiLevel::from_number(34);
    let encoded = serde_json::to_string(&level).expect("serialise");
    assert_eq!(encoded, "34", "an integer level must stay a JSON number");
    assert_eq!(level.major_u16(), Some(34));

    // The very same scalar, read back as a device record's field.
    let json = format!(
      r#"{{"id":"a","display_name":"A","avd_name":"emufleet_a","preset_id":"p",
          "api_level":{encoded},"abi":"arm64-v8a","tag":"google_apis",
          "status":"stopped","port":0,"created_at":"2026-08-29T00:00:00Z"}}"#
    );
    let device: Device = serde_json::from_str(&json).expect("deserialise");
    assert_eq!(device.api_level, 34);
    assert_eq!(device.api_level_u8(), 34);
  }

  /// A level that cannot be a number must not reach a device record by
  /// accident. `SystemImage::api_major` is `None` for these, which is what the
  /// UI filters on before it can call `create_device`.
  #[test]
  fn a_non_integer_api_level_cannot_masquerade_as_a_device_field() {
    for text in ["36.1", "35-ext15", "CANARY", "37.2-beta1"] {
      let level = ApiLevel::parse(text).expect(text);
      let encoded = serde_json::to_string(&level).expect("serialise");
      assert_eq!(encoded, format!("\"{text}\""), "must serialise as a string");

      let json = format!(
        r#"{{"id":"a","display_name":"A","avd_name":"emufleet_a","preset_id":"p",
            "api_level":{encoded},"abi":"arm64-v8a","tag":"google_apis",
            "status":"stopped","port":0,"created_at":"2026-08-29T00:00:00Z"}}"#
      );
      assert!(
        serde_json::from_str::<Device>(&json).is_err(),
        "{text} must be rejected, never truncated to its major"
      );
    }
    assert_eq!(ApiLevel::parse("CANARY").expect("parse").major_u16(), None);
    assert_eq!(
      ApiLevel::parse("36.1").expect("parse").major_u16(),
      Some(36)
    );
  }

  /// `api_level` widened from `u8` to `u16`, but the AVD and fingerprint layers
  /// still take a `u8`. The narrowing saturates rather than wrapping, so a
  /// nonsense value can never quietly become a plausible one.
  #[test]
  fn narrowing_to_u8_saturates_instead_of_wrapping() {
    let mut device = make_device("a");
    device.api_level = 300;
    assert_eq!(device.api_level_u8(), u8::MAX, "300 must not wrap to 44");
    device.api_level = 36;
    assert_eq!(device.api_level_u8(), 36);
  }

  #[test]
  fn backfilled_instance_ids_are_unique_and_persisted() {
    let dir = TempDir::new().expect("tempdir");
    std::fs::write(dir.path().join("devices.json"), LEGACY_DEVICES_JSON).expect("write fixture");

    let first = {
      let store = DeviceStore::new(dir.path().to_path_buf());
      let ids: Vec<String> = store.list().into_iter().map(|d| d.instance_id).collect();
      assert_ne!(ids[0], ids[1], "each record gets its own key");
      store
        .get("431b41c0-9440-41f0-b318-995d42f37341")
        .expect("device")
        .instance_id
    };

    let reloaded = DeviceStore::new(dir.path().to_path_buf());
    assert_eq!(
      reloaded
        .get("431b41c0-9440-41f0-b318-995d42f37341")
        .expect("device")
        .instance_id,
      first,
      "the backfill is written back, not recomputed every launch"
    );
  }

  #[test]
  fn a_corrupt_catalog_is_reported_rather_than_silently_emptied() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("devices.json");
    std::fs::write(&path, b"{\"a\": {truncated").expect("write");

    let store = DeviceStore::new(dir.path().to_path_buf());
    let warning = store.load_warning().expect("a warning");
    assert!(warning.contains("devices.json"), "{warning}");
    assert!(!path.exists(), "the unreadable file is moved aside");
    let kept: Vec<_> = std::fs::read_dir(dir.path())
      .expect("read dir")
      .flatten()
      .map(|e| e.file_name().to_string_lossy().into_owned())
      .filter(|name| name.contains("corrupt"))
      .collect();
    assert_eq!(kept.len(), 1, "the user's bytes are preserved: {kept:?}");
  }

  #[test]
  fn mark_booting_writes_status_port_and_instance_together() {
    let dir = TempDir::new().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    store.insert(make_device("a")).expect("insert");

    assert!(
      store
        .mark_booting(
          "a",
          5554,
          "inst-1",
          "2026-08-29T00:00:00Z".to_string(),
          false
        )
        .expect("mark")
    );

    // Read the file back, not the cache: the point is that one write carries
    // every field of the transition.
    let reloaded = DeviceStore::new(dir.path().to_path_buf());
    let device = reloaded.get("a").expect("device");
    assert_eq!(device.status, DeviceStatus::Booting);
    assert_eq!(device.port, 5554);
    assert_eq!(device.instance_id, "inst-1");
    assert_eq!(
      device.boot_started_at.as_deref(),
      Some("2026-08-29T00:00:00Z")
    );
  }

  #[test]
  fn mark_stopped_clears_the_port_so_no_stale_kill_is_possible() {
    let dir = TempDir::new().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    store.insert(make_device("a")).expect("insert");
    store
      .mark_booting(
        "a",
        5554,
        "inst-1",
        "2026-08-29T00:00:00Z".to_string(),
        false,
      )
      .expect("mark");

    store.mark_stopped("a").expect("stop");
    let device = store.get("a").expect("device");
    assert_eq!(device.status, DeviceStatus::Stopped);
    assert_eq!(device.port, 0, "a stopped device owns no port");
    assert_eq!(device.boot_started_at, None);
  }

  #[test]
  fn mark_error_records_a_reason_and_frees_the_port() {
    let dir = TempDir::new().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    store.insert(make_device("a")).expect("insert");
    store
      .mark_booting(
        "a",
        5554,
        "inst-1",
        "2026-08-29T00:00:00Z".to_string(),
        false,
      )
      .expect("mark");

    store
      .mutate("a", |device| {
        super::set_error(device, "boot timed out".to_string())
      })
      .expect("error");
    let device = store.get("a").expect("device");
    assert_eq!(device.status, DeviceStatus::Error);
    assert_eq!(device.error_message.as_deref(), Some("boot timed out"));
    assert_eq!(device.port, 0);
  }

  #[test]
  fn mark_running_clears_a_previous_error() {
    let dir = TempDir::new().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    store.insert(make_device("a")).expect("insert");
    store
      .mutate("a", |device| {
        super::set_error(device, "earlier failure".to_string())
      })
      .expect("error");
    store.mutate("a", super::set_running).expect("running");
    let device = store.get("a").expect("device");
    assert_eq!(device.status, DeviceStatus::Running);
    assert_eq!(device.error_message, None);
  }

  #[test]
  fn mutating_an_unknown_device_reports_false_without_writing() {
    let dir = TempDir::new().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    assert!(!store.mark_stopped("ghost").expect("no error"));
    assert!(
      !store
        .mutate("ghost", |device| super::set_error(
          device,
          "nope".to_string()
        ))
        .expect("no error")
    );
  }

  #[test]
  fn remove_drops_record_and_avd_files() {
    let dir = TempDir::new().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    store.insert(make_device("a")).expect("insert");
    // Simulate the AVD layout create_avd produces: <avd_name>.avd/ + <avd_name>.ini.
    let avd_dir = dir.path().join("emufleet_a.avd");
    let pointer = dir.path().join("emufleet_a.ini");
    std::fs::create_dir_all(&avd_dir).expect("mkdir");
    std::fs::write(avd_dir.join("config.ini"), b"stub").expect("write");
    std::fs::write(&pointer, b"stub").expect("write");

    delete_like_the_command(&store, "a").expect("remove");
    assert!(store.get("a").is_none());
    assert!(!avd_dir.exists(), "AVD dir should be removed");
    assert!(!pointer.exists(), "AVD pointer .ini should be removed");
  }

  /// The watcher writes from a snapshot taken up to eight seconds earlier. A
  /// guarded write must refuse once the record has moved on, or a device the
  /// user stopped in the meantime is flipped back by a stale conclusion.
  #[test]
  fn a_guarded_write_refuses_a_record_that_moved_since_the_snapshot() {
    let dir = TempDir::new().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    store.insert(make_device("a")).expect("insert");
    store
      .mark_booting(
        "a",
        5554,
        "inst-1",
        "2026-08-29T00:00:00Z".to_string(),
        false,
      )
      .expect("mark");
    // The snapshot said Booting on 5554; the user has since stopped it.
    store.mark_stopped("a").expect("stop");

    let wrote = store
      .mutate_if(
        "a",
        |device| device.status == DeviceStatus::Booting && device.port == 5554,
        |device| super::set_error(device, "boot deadline".to_string()),
      )
      .expect("no lock error");

    assert!(!wrote, "the guard must refuse a record that moved");
    let device = store.get("a").expect("device");
    assert_eq!(device.status, DeviceStatus::Stopped);
    assert_eq!(device.error_message, None);
  }

  #[test]
  fn a_guarded_write_lands_while_the_record_still_matches() {
    let dir = TempDir::new().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    store.insert(make_device("a")).expect("insert");
    store
      .mark_booting(
        "a",
        5554,
        "inst-1",
        "2026-08-29T00:00:00Z".to_string(),
        false,
      )
      .expect("mark");

    let wrote = store
      .mutate_if(
        "a",
        |device| device.status == DeviceStatus::Booting && device.port == 5554,
        super::set_stopped,
      )
      .expect("no lock error");

    assert!(wrote);
    assert_eq!(
      store.get("a").expect("device").status,
      DeviceStatus::Stopped
    );
    assert!(
      !store
        .mutate_if("ghost", |_| true, super::set_stopped)
        .expect("no lock error"),
      "an unknown device is not a write"
    );
  }

  /// A record must never be dropped while its AVD is still on disk: nothing in
  /// the app can reach the leftover gigabytes afterwards.
  #[cfg(unix)]
  #[test]
  fn a_failed_avd_delete_keeps_the_record_and_reports_why() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    store.insert(make_device("a")).expect("insert");
    let avd_dir = dir.path().join("emufleet_a.avd");
    std::fs::create_dir_all(&avd_dir).expect("mkdir");
    std::fs::write(avd_dir.join("config.ini"), b"stub").expect("write");
    // An unwritable parent is the portable stand-in for a Windows sharing
    // violation: the unlink is refused rather than silently skipped.
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).expect("chmod");

    let result = delete_like_the_command(&store, "a");
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).expect("chmod");

    if result.is_ok() {
      // Running as root, where no permission bit refuses anything.
      return;
    }
    let error = result.expect_err("the delete must be refused");
    assert!(error.contains("emufleet_a.avd"), "{error}");
    assert!(error.contains("still have it open"), "{error}");
    assert!(
      store.get("a").is_some(),
      "the record must survive so the user can retry"
    );
    assert!(avd_dir.exists());
  }

  #[test]
  fn active_covers_exactly_the_states_that_own_a_port() {
    assert!(DeviceStatus::Booting.is_active());
    assert!(DeviceStatus::Running.is_active());
    assert!(DeviceStatus::Stopping.is_active());
    assert!(DeviceStatus::NotResponding.is_active());
    assert!(!DeviceStatus::Stopped.is_active());
    assert!(!DeviceStatus::Error.is_active());
  }

  #[test]
  fn the_new_states_use_the_wire_names_the_frontend_expects() {
    assert_eq!(
      serde_json::to_value(DeviceStatus::NotResponding).expect("serialise"),
      "not_responding"
    );
    assert_eq!(
      serde_json::to_value(DeviceStatus::Stopping).expect("serialise"),
      "stopping"
    );
  }

  /// A record from before the audio fields keeps its sound and gets the
  /// microphone off.
  #[test]
  fn a_legacy_record_has_sound_on_and_the_microphone_off() {
    let dir = TempDir::new().expect("tempdir");
    std::fs::write(dir.path().join("devices.json"), LEGACY_DEVICES_JSON).expect("write fixture");
    let store = DeviceStore::new(dir.path().to_path_buf());
    for device in store.list() {
      assert!(device.sound);
      assert!(!device.microphone);
      assert_eq!(device.applied_locale, None);
    }
  }

  #[test]
  fn a_restart_keeps_the_port_and_starts_a_new_boot_clock() {
    let dir = TempDir::new().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    store.insert(make_device("a")).expect("insert");
    store
      .mark_booting(
        "a",
        5554,
        "inst-1",
        "2026-08-29T00:00:00Z".to_string(),
        false,
      )
      .expect("mark");
    store.mutate("a", super::set_running).expect("running");

    assert!(
      store
        .mark_restarting("a", "2026-08-29T01:00:00Z".to_string())
        .expect("restart")
    );
    let device = store.get("a").expect("device");
    assert_eq!(device.status, DeviceStatus::Booting);
    assert_eq!(device.port, 5554);
    assert_eq!(device.instance_id, "inst-1");
    assert_eq!(
      device.boot_started_at.as_deref(),
      Some("2026-08-29T01:00:00Z")
    );

    store.mark_stopped("a").expect("stop");
    assert!(
      !store
        .mark_restarting("a", "2026-08-29T02:00:00Z".to_string())
        .expect("no error"),
      "a stopped device cannot be restarted"
    );
  }

  #[test]
  fn api_level_narrows_without_wrapping() {
    let mut device = make_device("a");
    device.api_level = 36;
    assert_eq!(device.api_level_u8(), 36);
    device.api_level = 300;
    assert_eq!(
      device.api_level_u8(),
      u8::MAX,
      "saturates instead of wrapping"
    );
  }

  #[test]
  fn backfill_only_touches_records_without_a_key() {
    let mut map = HashMap::new();
    map.insert("a".to_string(), make_device("a"));
    let mut without = make_device("b");
    without.instance_id = String::new();
    map.insert("b".to_string(), without);

    assert_eq!(backfill_instance_ids(&mut map), 1);
    assert_eq!(map["a"].instance_id, "instance-a", "untouched");
    assert!(!map["b"].instance_id.is_empty());
    assert_eq!(backfill_instance_ids(&mut map), 0, "idempotent");
  }
}
