//! Device catalog, lifecycle, and app-config commands.
//!
//! Every lifecycle command here is an `async fn`. A plain `pub fn` marked
//! `#[tauri::command]` compiles to `ExecutionContext::Blocking` and runs inline
//! on the IPC thread, so a single wedged `adb` call froze the whole UI. Tauri
//! also requires an async command that takes a `State<'_, T>` to return a
//! `Result`, which is why even the probe command returns one.
//!
//! The stores guard their data with `std::sync::Mutex`. A `MutexGuard` alive
//! across an `.await` makes the command's future `!Send` and fails to compile,
//! so every critical section below is a short synchronous call with no
//! suspension point inside it.

use crate::avd_manager;
use crate::catalog::{self, DevicePreset};
use crate::config::{AppConfig, ConfigStore};
use crate::device::{self, Device, DeviceStore};
use crate::emulator::EmulatorStore;
use crate::hostcheck;
use crate::lifecycle::{self, Fleet};
use crate::paths;
use crate::runtime::watcher::{self, DeviceStatusEvent};
use crate::sdk;
use tauri::{AppHandle, Manager, State};

#[tauri::command]
pub fn list_device_presets() -> Vec<DevicePreset> {
  catalog::DEVICE_CATALOG.to_vec()
}

#[tauri::command]
pub fn list_devices(devices: State<'_, DeviceStore>) -> Vec<Device> {
  devices.list()
}

/// A warning about the last read of `devices.json`, or `None` when it was
/// clean. Errors used to be discarded with `let _ =`, so a corrupt catalog
/// looked exactly like an empty one.
#[tauri::command]
pub fn device_store_warning(devices: State<'_, DeviceStore>) -> Option<String> {
  devices.load_warning()
}

#[derive(serde::Deserialize)]
pub struct CreateDeviceArgs {
  pub preset_id: String,
  pub display_name: String,
  /// The full level of the image (`34`, or `"36.1"`).
  pub api_level: crate::sdk::api_level::ApiLevel,
  pub abi: String,
  pub tag: String,
}

/// Create an AVD and record it.
///
/// `async` on purpose: the body copies `userdata.img` and, on the first call
/// after a bootstrap, spawns `emulator-check` and `emulator -help-gpu`. A plain
/// `pub fn` would run all of that inline on the IPC thread.
#[tauri::command]
pub async fn create_device(
  args: CreateDeviceArgs,
  devices: State<'_, DeviceStore>,
) -> Result<Device, String> {
  create_and_record(args, &devices).await
}

/// Build an AVD and add it to the fleet. The one creation path: the command
/// above and first-run setup (`commands::setup`) both use it.
pub(crate) async fn create_and_record(
  args: CreateDeviceArgs,
  devices: &DeviceStore,
) -> Result<Device, String> {
  let created = tauri::async_runtime::spawn_blocking(move || build_avd(args))
    .await
    .map_err(|e| format!("create task: {e}"))??;
  devices.insert(created.clone())?;
  Ok(created)
}

/// Everything in a creation that touches the filesystem or spawns a process.
/// Runs on a blocking worker, never on the thread that dispatches commands.
fn build_avd(args: CreateDeviceArgs) -> Result<Device, String> {
  let sdk_path = sdk::detect_sdk().ok_or("No Android SDK detected. Run bootstrap first.")?;
  let preset = catalog::find_preset(&args.preset_id).ok_or("Unknown device preset")?;
  // The emulator does not translate between CPU architectures, so an x86_64
  // image on an aarch64 host builds an AVD that can never boot. Refuse it here
  // with the reason, rather than let the user discover it 180 seconds into a
  // boot deadline. An ABI the table does not recognise is deliberately allowed
  // through -- only a positively unsupported one blocks.
  let abi_verdict = hostcheck::abi_supported_on_host(&args.abi);
  if abi_verdict.blocks_creation() {
    return Err(abi_verdict.reason);
  }
  // `hw.gpu.mode` is frozen into `config.ini` at creation and is what the
  // emulator's own `-gpu auto` resolves to, so it has to be this machine's
  // measured answer rather than a compiled-in guess.
  let gpu_mode = hostcheck::host_capabilities().gpu.mode;
  let mut created = avd_manager::create_avd(
    &sdk_path,
    &paths::devices_dir(),
    &avd_manager::NewAvd {
      preset: &preset,
      display_name: &args.display_name,
      api_level: &args.api_level,
      abi: &args.abi,
      tag: &args.tag,
      gpu_mode: &gpu_mode,
    },
  )?;
  created.instance_id = device::new_instance_id();
  // Quick Boot for a new device: a stop now waits for the emulator to save,
  // so the next start loads that state instead of a cold boot.
  created.boot_policy = crate::snapshot::BootPolicy::QuickBoot;
  Ok(created)
}

/// Delete a device and its AVD.
///
/// `async` for the same reason as [`create_device`]: the unlink is a recursive
/// removal of an AVD tree that is routinely gigabytes.
#[tauri::command]
pub async fn delete_device(
  id: String,
  devices: State<'_, DeviceStore>,
  emulator: State<'_, EmulatorStore>,
  settings: State<'_, crate::devsettings::SettingsStore>,
) -> Result<(), String> {
  let Some(existing) = devices.get(&id) else {
    return Ok(());
  };
  refuse_delete_while_live(
    &existing,
    emulator.is_running_instance(&existing.instance_id),
  )?;
  let Some((devices_dir, avd_name)) = devices.avd_files(&id) else {
    return Ok(());
  };
  // The AVD's on-disk data lives at `<devices_dir>/<avd_name>.avd` and its
  // pointer file at `<devices_dir>/<avd_name>.ini`. Both go before the record
  // does, and a refusal is reported rather than swallowed.
  tauri::async_runtime::spawn_blocking(move || {
    avd_manager::delete_avd_files(&devices_dir, &avd_name)
  })
  .await
  .map_err(|e| format!("delete task: {e}"))??;

  // Everything else keyed by this device id goes with it. Device ids are
  // uuids and are not reused, but these documents outlive the catalog entry
  // and one of them holds a **proxy password in plain text** — leaving that on
  // disk for a device the user deleted is the part that matters. Both are
  // best-effort on purpose: a settings file that will not write must not fail
  // a deletion that has already happened on disk.
  if let Err(e) = settings.forget(&id) {
    log::warn!("could not drop stored settings for the deleted device {id}: {e}");
  }
  if let Err(e) = crate::nettools::settings().forget(&id) {
    log::warn!("could not drop stored network settings for the deleted device {id}: {e}");
  }
  crate::folder::forget(&id);
  // Its route assignment, so the route can be deleted later.
  crate::egress::forget_device(&id);
  // A stop keeps the loaded GPS route and the last position for the next
  // start; a delete drops them.
  crate::widgets::geo::state().forget(&id);
  // Sync groups naming a device this fleet no longer has are pruned on read,
  // but a group whose *leader* is gone can never be driven again, so it is
  // worth dropping at the moment the leader goes rather than on next read.
  let known: std::collections::BTreeSet<String> =
    devices.list().into_iter().map(|device| device.id).collect();
  if let Err(e) = crate::stream::sync::groups().retain_devices(&known) {
    log::warn!("could not prune sync groups after deleting {id}: {e}");
  }

  devices.forget(&id)
}

/// A device may only be deleted when nothing of it is still running.
///
/// The recorded status alone is not enough. A device whose emulator is alive
/// but whose probe went quiet is recorded as `Stopped`, and deleting it then
/// `remove_dir_all`s the AVD out from under a live QEMU. The child handle this
/// process holds is the second, independent piece of evidence.
fn refuse_delete_while_live(device: &Device, has_process: bool) -> Result<(), String> {
  if device.status.is_active() {
    return Err(format!(
      "{} is still running. Stop it before deleting it.",
      device.display_name
    ));
  }
  if has_process {
    return Err(format!(
      "{} still has an emulator process from an earlier start. Stop it before deleting it.",
      device.display_name
    ));
  }
  Ok(())
}

#[tauri::command]
pub async fn start_device(
  app: AppHandle,
  id: String,
  headless: bool,
  devices: State<'_, DeviceStore>,
  emulator: State<'_, EmulatorStore>,
  settings: State<'_, crate::devsettings::SettingsStore>,
) -> Result<u16, String> {
  let device = devices.get(&id).ok_or("Device not found")?;
  let fleet = Fleet {
    app: Some(&app),
    devices: &devices,
    emulator: &emulator,
    settings: &settings,
  };
  let started = lifecycle::launch::launch(
    &fleet,
    lifecycle::launch::Launch {
      device: &device,
      role: lifecycle::launch::Role::Primary,
      headless,
    },
  )
  .await?;
  Ok(started.launched.console_port)
}

#[tauri::command]
pub async fn stop_device(
  app: AppHandle,
  id: String,
  devices: State<'_, DeviceStore>,
  emulator: State<'_, EmulatorStore>,
) -> Result<(), String> {
  let device = devices.get(&id).ok_or("Device not found")?;
  let settings = app.state::<crate::devsettings::SettingsStore>();
  let fleet = Fleet {
    app: Some(&app),
    devices: &devices,
    emulator: &emulator,
    settings: &settings,
  };
  let outcome = lifecycle::stop::stop(&fleet, &device).await?;
  lifecycle::stop::describe(&device, &outcome).map(|_| ())
}

/// Restart a running device's guest. The device keeps its record, its port,
/// its live screen and its route; the status goes to `booting`, then
/// `running`.
#[tauri::command]
pub async fn restart_device(
  app: AppHandle,
  id: String,
  devices: State<'_, DeviceStore>,
  emulator: State<'_, EmulatorStore>,
  settings: State<'_, crate::devsettings::SettingsStore>,
) -> Result<(), String> {
  let device = devices.get(&id).ok_or("Device not found")?;
  let fleet = Fleet {
    app: Some(&app),
    devices: &devices,
    emulator: &emulator,
    settings: &settings,
  };
  lifecycle::restart::restart(&fleet, &device).await
}

/// Open a device's emulator log in the system's text viewer. `false` when the
/// device has never started, so there is no log. The log holds the emulator's
/// stdout and stderr of the last start; the start before is beside it as
/// `<id>.prev.log`. The path is made here from the device id, so the window
/// cannot open any other file.
#[tauri::command]
pub fn open_device_log(
  id: String,
  app: tauri::AppHandle,
  devices: State<'_, DeviceStore>,
) -> Result<bool, String> {
  use tauri_plugin_opener::OpenerExt;
  if devices.get(&id).is_none() {
    return Ok(false);
  }
  let path = crate::runtime::output::device_log(&id);
  if !path.is_file() {
    return Ok(false);
  }
  app
    .opener()
    .open_path(path.to_string_lossy(), None::<&str>)
    .map(|()| true)
    .map_err(|error| error.to_string())
}

/// The sound and microphone of a device. They apply at its next start.
#[tauri::command]
pub fn set_device_audio(
  id: String,
  sound: bool,
  microphone: bool,
  devices: State<'_, DeviceStore>,
) -> Result<Device, String> {
  let changed = devices.mutate(&id, |device| {
    device.sound = sound;
    device.microphone = microphone;
  })?;
  if !changed {
    return Err("Device not found".to_string());
  }
  devices
    .get(&id)
    .ok_or_else(|| "Device not found".to_string())
}

/// Probe one device now and return the full boot report.
///
/// This used to return a bare `bool`, throwing away the four boot barriers the
/// probe already knew about. The frontend no longer schedules it on a timer —
/// [`crate::runtime::watcher`] does the polling — but a user-initiated refresh
/// still wants a synchronous answer.
#[tauri::command]
pub async fn check_device_alive(
  app: AppHandle,
  id: String,
) -> Result<Option<DeviceStatusEvent>, String> {
  Ok(watcher::probe_device(&app, &id).await)
}

/// Re-probe every active device now and return what changed.
#[tauri::command]
pub async fn refresh_device_status(app: AppHandle) -> Result<Vec<DeviceStatusEvent>, String> {
  Ok(watcher::run_tick(&app).await)
}

#[tauri::command]
pub fn get_app_config(config: State<'_, ConfigStore>) -> AppConfig {
  config.get()
}

#[cfg(test)]
mod tests {
  use super::{CreateDeviceArgs, refuse_delete_while_live};
  use crate::device::{Device, DeviceStatus};

  fn device(status: DeviceStatus) -> Device {
    Device {
      id: "a".to_string(),
      display_name: "My Pixel".to_string(),
      avd_name: "emufleet_a".to_string(),
      status,
      instance_id: "instance-a".to_string(),
      ..Device::default()
    }
  }

  /// The recorded status is not proof the emulator is gone. A device whose
  /// probe went quiet reads as `Stopped` while its QEMU is alive, and deleting
  /// it recursively removes the AVD out from under that process.
  #[test]
  fn a_stopped_record_with_a_live_process_is_still_refused() {
    let error = refuse_delete_while_live(&device(DeviceStatus::Stopped), true)
      .expect_err("a held process must block the delete");
    assert!(error.contains("My Pixel"), "{error}");
    assert!(error.contains("Stop it"), "{error}");
  }

  #[test]
  fn a_settled_device_with_no_process_is_deletable() {
    for status in [DeviceStatus::Stopped, DeviceStatus::Error] {
      assert!(refuse_delete_while_live(&device(status), false).is_ok());
    }
    for status in [DeviceStatus::Running, DeviceStatus::Booting] {
      assert!(
        refuse_delete_while_live(&device(status), false).is_err(),
        "{status:?} must still be refused"
      );
    }
  }

  /// A `#[tauri::command] pub fn` compiles to `ExecutionContext::Blocking` and
  /// runs inline on the thread that dispatches IPC, so the filesystem and
  /// subprocess work in these two would freeze the window. Only an `async fn`
  /// satisfies this bound; making either of them synchronous again stops the
  /// crate compiling.
  #[test]
  fn the_filesystem_lifecycle_commands_are_async() {
    fn assert_async_2<A, B, F: std::future::Future>(_: fn(A, B) -> F) {}
    fn assert_async_4<A, B, C, D, F: std::future::Future>(_: fn(A, B, C, D) -> F) {}
    assert_async_4(super::delete_device);
    assert_async_2(super::create_device);
  }

  #[test]
  fn create_args_accept_the_api_levels_the_ui_sends() {
    let args: CreateDeviceArgs = serde_json::from_str(
      r#"{"preset_id":"google-pixel-8-2023","display_name":"P8","api_level":36,"abi":"arm64-v8a","tag":"google_apis"}"#,
    )
    .expect("deserialise");
    assert_eq!(args.api_level.to_string(), "36");
    assert_eq!(args.display_name, "P8");
    let dotted: CreateDeviceArgs = serde_json::from_str(
      r#"{"preset_id":"p","display_name":"P","api_level":"36.1","abi":"arm64-v8a","tag":"google_apis"}"#,
    )
    .expect("deserialise");
    assert_eq!(dotted.api_level.dir_name(), "android-36.1");
  }
}
