//! AVD hardware-editing and disk-resizing commands.
//!
//! All of the real work lives in `crate::avd`, which has no dependency on
//! Tauri, the device store or the SDK layer. This module is only the glue:
//! resolve a device id to its AVD directory and its system-image tag, refuse
//! the destructive paths while the device is up, and hand the results back.
//!
//! `config.ini` is the single source of truth for RAM, cores and resolution.
//! None of it is mirrored into `devices.json`, because the emulator rewrites
//! `config.ini` behind this app's back (it re-applies the 6 GiB data-partition
//! floor and stamps `hw.device.hash2`), and a cached copy would drift.
//!
//! # Every command here is an `async fn` whose body runs on a blocking worker
//!
//! A `#[tauri::command] pub fn` compiles to `ExecutionContext::Blocking`, which
//! runs the body *inline on the thread that dispatches IPC* — on macOS that is
//! the UI thread. Every command in this module spawns host processes and waits
//! on them: `qemu-img`, `e2fsck`, `resize2fs`, `tune2fs`, a lock probe, and in
//! [`finish_disk_resize`] a poll of `adb get-state` that is allowed to run for
//! [`ADB_ROOT_TIMEOUT`] before it gives up. All seven were plain `pub fn`, so a
//! resize on a device whose `adbd` never came back froze the window — no
//! repaint, no other command dispatched, no cancel — for minutes. They are
//! `async fn` now and hand the whole body to [`blocking`], the way
//! `commands::device` already does for `create_device` and `delete_device`.
//!
//! [`resolve`] runs before the hop and returns an owned `Target`, so the
//! `DeviceStore` guard is taken and dropped synchronously and nothing crosses
//! the await.

use crate::avd::disk::{self, DiskInfo, GuestResizeOutcome, ResizeOutcome};
use crate::avd::edit::{self, DeviceHardware, HardwareLimits, HardwareSettings};
use crate::avd::ini::IniFile;
use crate::avd::limits::DeviceClass;
use crate::avd::tools;
use crate::catalog::{self, FormFactor};
use crate::device::{Device, DeviceStatus, DeviceStore};
use crate::paths;
use crate::sdk;
use std::path::PathBuf;
use std::time::Duration;
use tauri::State;

/// How long to wait for the transport to come back after `adb root`.
const ADB_ROOT_TIMEOUT: Duration = Duration::from_secs(120);

fn form_factor_name(form_factor: FormFactor) -> &'static str {
  match form_factor {
    FormFactor::Phone => "phone",
    FormFactor::Tablet => "tablet",
    FormFactor::Foldable => "foldable",
  }
}

/// Run a command body on the blocking pool.
///
/// Tauri's async runtime is tokio, so an `async fn` body runs on a runtime
/// worker; blocking there would stall every other command instead of the UI
/// thread, which is no better. The work below is all synchronous filesystem
/// and subprocess work, so it belongs on the blocking pool.
async fn blocking<T, F>(work: F) -> Result<T, String>
where
  F: FnOnce() -> Result<T, String> + Send + 'static,
  T: Send + 'static,
{
  tauri::async_runtime::spawn_blocking(work)
    .await
    .map_err(|error| format!("the worker running this task did not finish: {error}"))?
}

/// Everything the pure layer needs about one device.
struct Target {
  device: Device,
  avd_dir: PathBuf,
  emulator_dir: PathBuf,
  class: DeviceClass,
  guest_64bit: bool,
}

fn resolve(id: &str, devices: &DeviceStore) -> Result<Target, String> {
  let device = devices.get(id).ok_or("Device not found")?;
  let sdk_path = sdk::detect_sdk().ok_or("No Android SDK detected. Run bootstrap first.")?;
  // A preset that has since left the catalog must not block an edit: fall back
  // to a phone, which is the least restrictive RAM floor.
  let form_factor = catalog::find_preset(&device.preset_id)
    .map(|preset| form_factor_name(preset.form_factor))
    .unwrap_or("phone");
  Ok(Target {
    class: edit::device_class_for(&device.tag, form_factor),
    guest_64bit: edit::abi_is_64_bit(&device.abi),
    avd_dir: edit::avd_dir(&paths::devices_dir(), &device.avd_name),
    emulator_dir: tools::emulator_dir(&sdk_path),
    device,
  })
}

/// This app's own view of the device, which is *additional* to the on-disk
/// lock check, never a replacement for it: the user may have started the same
/// AVD from Android Studio, which EmuFleet cannot see.
fn refuse_if_this_app_started_it(device: &Device, action: &str) -> Result<(), String> {
  if !device.status.is_active() {
    return Ok(());
  }
  Err(format!(
    "{} is {}. Stop it before you {action}.",
    device.display_name,
    match device.status {
      DeviceStatus::Booting => "still booting",
      _ => "running",
    }
  ))
}

#[tauri::command]
pub async fn read_device_hardware(
  id: String,
  devices: State<'_, DeviceStore>,
) -> Result<DeviceHardware, String> {
  let target = resolve(&id, &devices)?;
  // `read_hardware` runs the on-disk lock probe, which spawns `ps` and, for a
  // leftover `multiinstance.lock`, `lsof`.
  blocking(move || {
    edit::read_hardware(
      &target.avd_dir,
      target.device.api_level,
      target.class,
      edit::host_is_64_bit(),
      target.guest_64bit,
    )
  })
  .await
}

#[tauri::command]
pub async fn device_hardware_limits(
  id: String,
  devices: State<'_, DeviceStore>,
) -> Result<HardwareLimits, String> {
  let target = resolve(&id, &devices)?;
  // The current RAM only shifts the reported heap band, so read `config.ini`
  // straight rather than going through `read_hardware`, which would spend a
  // process spawn on the lock probe for nothing.
  blocking(move || {
    let config = IniFile::load(&edit::config_ini_path(&target.avd_dir))?;
    Ok(edit::hardware_limits(
      target.device.api_level,
      target.class,
      edit::host_is_64_bit(),
      target.guest_64bit,
      edit::settings_from_ini(&config).ram_mb,
    ))
  })
  .await
}

#[tauri::command]
pub async fn update_device_hardware(
  id: String,
  settings: HardwareSettings,
  devices: State<'_, DeviceStore>,
) -> Result<DeviceHardware, String> {
  let target = resolve(&id, &devices)?;
  refuse_if_this_app_started_it(&target.device, "change its hardware")?;
  blocking(move || {
    let lock = edit::read_lock(&target.avd_dir);
    if lock.locked {
      return Err(lock.detail);
    }
    // A snapshot of the old hardware cannot load on the new one.
    let current = IniFile::load(&edit::config_ini_path(&target.avd_dir))?;
    if edit::settings_from_ini(&current) != settings {
      let qemu_img = tools::qemu_img(&target.emulator_dir).ok();
      crate::snapshot::invalidate::clear_for_change(
        &target.avd_dir,
        qemu_img.as_deref(),
        "change its hardware",
      )?;
    }
    edit::update_hardware(
      &target.avd_dir,
      &settings,
      target.device.api_level,
      target.class,
      edit::host_is_64_bit(),
      target.guest_64bit,
    )
  })
  .await
}

#[tauri::command]
pub async fn disk_info(id: String, devices: State<'_, DeviceStore>) -> Result<DiskInfo, String> {
  let target = resolve(&id, &devices)?;
  // `qemu-img info` per image.
  blocking(move || disk::disk_info(&target.avd_dir, &target.emulator_dir, &target.device.tag)).await
}

/// Host phase of a growth. The AVD must be stopped: `qemu-img` cannot safely
/// resize an image qemu still has open.
#[tauri::command]
pub async fn resize_disk(
  id: String,
  target_bytes: u64,
  allow_wipe: bool,
  devices: State<'_, DeviceStore>,
) -> Result<ResizeOutcome, String> {
  let target = resolve(&id, &devices)?;
  refuse_if_this_app_started_it(&target.device, "resize its disk")?;
  // `e2fsck -f -y`, `qemu-img resize`, `resize2fs` and `tune2fs -l` over an
  // image that is routinely gigabytes, plus the lock probe before them.
  blocking(move || {
    let lock = edit::read_lock(&target.avd_dir);
    if lock.locked {
      return Err(lock.detail);
    }
    disk::resize_disk(
      &target.avd_dir,
      &target.emulator_dir,
      &target.device.tag,
      target_bytes,
      allow_wipe,
    )
  })
  .await
}

/// In-guest half of a `grow_keeping_data` resize, run once the AVD is back up.
///
/// Required: AOSP `fs_mgr` has no resize-to-fit logic, so the block device is
/// bigger but the ext4 inside it is not until this runs.
#[tauri::command]
pub async fn finish_disk_resize(
  id: String,
  devices: State<'_, DeviceStore>,
) -> Result<GuestResizeOutcome, String> {
  let target = resolve(&id, &devices)?;
  let sdk_path = sdk::detect_sdk().ok_or("No Android SDK detected.")?;
  if target.device.port == 0 {
    return Err(format!(
      "{} is not running. Start it, then finish the resize.",
      target.device.display_name
    ));
  }
  // The longest-running command in this module by far: `adb root`, then a
  // `get-state` poll bounded only by ADB_ROOT_TIMEOUT, then `resize2fs` and
  // `df` in the guest. Minutes, on a worker rather than on the IPC thread.
  blocking(move || {
    let outcome = disk::finish_guest_resize(
      &sdk::get_adb_path(&sdk_path),
      &format!("emulator-{}", target.device.port),
      ADB_ROOT_TIMEOUT,
    )?;
    // Once the guest has grown the filesystem into the new space, the growth
    // can never be undone: shrinking the qcow2 now would truncate an ext4 that
    // spans it. Dropping the marker is what makes `rollback_disk_resize`
    // refuse from here on.
    if outcome.resized {
      disk::clear_pending_growth(&target.avd_dir)?;
    }
    Ok(outcome)
  })
  .await
}

/// Undo a host-phase growth whose guest half never completed.
///
/// Safe only while nothing has been written into the new space, and that is
/// enforced rather than assumed: [`disk::rollback_growth`] refuses unless the
/// AVD still carries the pending-growth marker its host phase wrote, and
/// unless `previous_bytes` is exactly the size that marker records. A
/// successful [`finish_disk_resize`] removes the marker, so from that moment
/// this command can only refuse.
#[tauri::command]
pub async fn rollback_disk_resize(
  id: String,
  previous_bytes: u64,
  devices: State<'_, DeviceStore>,
) -> Result<Vec<String>, String> {
  let target = resolve(&id, &devices)?;
  refuse_if_this_app_started_it(&target.device, "roll its disk back")?;
  blocking(move || {
    let lock = edit::read_lock(&target.avd_dir);
    if lock.locked {
      return Err(lock.detail);
    }
    disk::rollback_growth(&target.avd_dir, &target.emulator_dir, previous_bytes)
  })
  .await
}

#[cfg(test)]
mod tests {
  use super::*;

  /// A `#[tauri::command] pub fn` compiles to `ExecutionContext::Blocking` and
  /// runs inline on the thread that dispatches IPC. Every command here spawns
  /// host processes and waits on them — `qemu-img`, `e2fsck`, `resize2fs`, an
  /// `lsof` lock probe, and in `finish_disk_resize` an `adb get-state` poll
  /// bounded only by `ADB_ROOT_TIMEOUT` — so as plain `pub fn`s they froze the
  /// window for as long as the tools took. Only an `async fn` satisfies this
  /// bound; making any of them synchronous again stops the crate compiling.
  ///
  /// The same guard is in `commands::adb`; this module is the one that did not
  /// have it, which is how all seven stayed synchronous.
  #[test]
  fn every_avd_command_is_async() {
    fn assert_async_2<A, B, F: std::future::Future>(_: fn(A, B) -> F) {}
    fn assert_async_3<A, B, C, F: std::future::Future>(_: fn(A, B, C) -> F) {}
    fn assert_async_4<A, B, C, D, F: std::future::Future>(_: fn(A, B, C, D) -> F) {}

    assert_async_2(read_device_hardware);
    assert_async_2(device_hardware_limits);
    assert_async_3(update_device_hardware);
    assert_async_2(disk_info);
    assert_async_4(resize_disk);
    assert_async_2(finish_disk_resize);
    assert_async_3(rollback_disk_resize);
  }

  /// Being an `async fn` is only half of it: an `async fn` that runs the
  /// blocking body inline stalls a tokio worker instead of the IPC thread.
  /// Every one of them has to hand the work to [`blocking`].
  #[test]
  fn every_avd_command_hands_its_body_to_a_blocking_worker() {
    let source = include_str!("avd.rs");
    for name in [
      "pub async fn read_device_hardware(",
      "pub async fn device_hardware_limits(",
      "pub async fn update_device_hardware(",
      "pub async fn disk_info(",
      "pub async fn resize_disk(",
      "pub async fn finish_disk_resize(",
      "pub async fn rollback_disk_resize(",
    ] {
      let body = source
        .split_once(name)
        .unwrap_or_else(|| panic!("{name} is still declared here"))
        .1
        .split_once("\n}\n")
        .expect("the command has a body")
        .0;
      assert!(
        body.contains("blocking(move ||"),
        "{name} must run its body on a blocking worker"
      );
    }
  }

  #[test]
  fn form_factors_map_onto_the_names_the_class_helper_expects() {
    assert_eq!(
      edit::device_class_for("google_apis", form_factor_name(FormFactor::Phone)),
      DeviceClass::Phone
    );
    assert_eq!(
      edit::device_class_for("google_apis", form_factor_name(FormFactor::Tablet)),
      DeviceClass::Tablet
    );
    assert_eq!(
      edit::device_class_for("google_apis", form_factor_name(FormFactor::Foldable)),
      DeviceClass::Foldable
    );
  }

  fn device_with(status: DeviceStatus) -> Device {
    Device {
      id: "a".to_string(),
      display_name: "My Pixel".to_string(),
      avd_name: "emufleet_a".to_string(),
      preset_id: "google-pixel-8-2023".to_string(),
      api_level: 34,
      abi: "arm64-v8a".to_string(),
      tag: "google_apis".to_string(),
      status,
      port: 0,
      created_at: "2026-05-18T00:00:00Z".to_string(),
      ..Device::default()
    }
  }

  #[test]
  fn a_stopped_or_errored_device_is_editable() {
    for status in [DeviceStatus::Stopped, DeviceStatus::Error] {
      assert!(refuse_if_this_app_started_it(&device_with(status), "edit").is_ok());
    }
  }

  #[test]
  fn a_running_or_booting_device_is_refused_by_name() {
    for status in [DeviceStatus::Running, DeviceStatus::Booting] {
      let error = refuse_if_this_app_started_it(&device_with(status), "change its hardware")
        .expect_err("must refuse");
      assert!(error.contains("My Pixel"), "{error}");
      assert!(error.contains("change its hardware"), "{error}");
    }
  }
}
