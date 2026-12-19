//! Networking commands: port mappings, DNS and packet capture. A device's
//! proxy is its route: see [`crate::commands::egress`].
//!
//! The work is in [`crate::nettools`], which knows nothing about Tauri. This
//! module resolves a device id to something that can be reached, calls the
//! service layer, and hands back a serialisable answer.
//!
//! # Every command is `async`
//!
//! A `#[tauri::command] pub fn` compiles to `ExecutionContext::Blocking` and
//! runs inline on the thread that dispatches IPC. Every command here waits on
//! a socket or on `adb`, so a single unreachable emulator on that thread would
//! freeze the window.
//!
//! # Three kinds of mapping, three pairs of commands
//!
//! They are deliberately **not** merged behind one "add a port mapping" call,
//! because they are not one thing (see [`crate::nettools::redirect`]). Merging
//! them would mean a UI that cannot explain which one it just made, and the
//! difference is the part users get wrong.
//!
//! * [`add_redirect`] — the emulator's own host → guest redirection.
//! * [`add_forward`] — `adb forward`, host → guest.
//! * [`add_reverse`] — `adb reverse`, guest → host. The one that makes a dev
//!   server on this computer reachable from inside the emulator.
//!
//! # What each setting needs to take effect
//!
//! Stated here because it is the difference between a working feature and a
//! silent no-op, and the UI copy in `nettools.json` repeats it:
//!
//! * Redirects, forwards, reverses and **live** capture: at once.
//! * DNS: at the next start, always. No console verb changes it.
//! * Boot capture (`-tcpdump`): at the next start.

use crate::adb::Adb;
use crate::adb::serial::{self, Serial};
use crate::console::verb::{IpFamily, RedirProtocol};
use crate::console::{ConsoleTarget, Verb, pool};
use crate::device::{Device, DeviceStore};
use crate::nettools::capture::{
  self, CaptureFile, CaptureMode, CaptureStatus, LiveCapture, PcapFile,
};
use crate::nettools::proxy::DnsServers;
use crate::nettools::redirect::{self, AdbMapping, RedirectRule};
use crate::nettools::{self, LaunchPlan, NetError, NetErrorKind, WifiSupport, settings};
use crate::sdk;
use serde::Serialize;
use tauri::State;

// ---------------------------------------------------------------------------
// Resolution
// ---------------------------------------------------------------------------

/// The device record, or a sentence saying why there isn't one.
fn device_record(id: &str, devices: &DeviceStore) -> Result<Device, NetError> {
  devices.get(id).ok_or_else(|| {
    NetError::new(
      NetErrorKind::DeviceUnavailable,
      "That device is not in the catalog. It may have been deleted.",
    )
  })
}

/// A console target for a device that is up.
///
/// Refuses a stopped device by name, because "Pixel 8 is not running" is
/// something a user can act on and "could not reach the console on port 0" is
/// not.
fn console_target(id: &str, devices: &DeviceStore) -> Result<ConsoleTarget, NetError> {
  let device = device_record(id, devices)?;
  if !device.status.is_active() || device.port == 0 {
    return Err(NetError::new(
      NetErrorKind::DeviceUnavailable,
      format!(
        "{} is not running. Start it before changing its network settings.",
        device.display_name
      ),
    ));
  }
  Ok(ConsoleTarget {
    instance_id: device.instance_id,
    port: device.port,
    adb_path: sdk::detect_sdk().map(|sdk| sdk::get_adb_path(&sdk)),
  })
}

/// An `adb` and a serial **proved** to still be this device.
///
/// A console port is a lease: the moment a device stops, `emulator-5554`
/// belongs to whichever device starts next. Adding a port forward to a stale
/// serial would open a hole into a stranger's device, so the identity is
/// re-checked before anything is sent, exactly as [`crate::commands::adb`]
/// does.
async fn adb_target(id: &str, devices: &DeviceStore) -> Result<(Adb, Serial), NetError> {
  let device = device_record(id, devices)?;
  let adb = Adb::detect().map_err(NetError::from)?;
  let serial = serial::resolve_device(&adb, &device)
    .await
    .map_err(|e| NetError::new(NetErrorKind::DeviceUnavailable, e.to_string()))?;
  Ok((adb, serial))
}

// ---------------------------------------------------------------------------
// Emulator redirections
// ---------------------------------------------------------------------------

/// Every emulator-level redirection this device holds.
///
/// These are the emulator's own host → guest rules, not `adb forward`. They
/// bind on loopback only.
#[tauri::command]
pub async fn list_redirects(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<Vec<RedirectRule>, NetError> {
  let target = console_target(&device_id, &devices)?;
  redirect::list_redirects(&target).await
}

/// Add an emulator redirection from a host port to a port inside the device.
///
/// `family` defaults to IPv4, which is what `redir add` uses; IPv6 goes
/// through `redir add-ipv6` and keeps an independent binding on the same
/// number.
#[tauri::command]
pub async fn add_redirect(
  device_id: String,
  protocol: RedirProtocol,
  host_port: u16,
  guest_port: u16,
  family: Option<IpFamily>,
  devices: State<'_, DeviceStore>,
) -> Result<RedirectRule, NetError> {
  let target = console_target(&device_id, &devices)?;
  redirect::add_redirect(
    &target,
    family.unwrap_or(IpFamily::V4),
    protocol,
    host_port,
    guest_port,
  )
  .await
}

/// Remove an emulator redirection, named by protocol and host port.
#[tauri::command]
pub async fn remove_redirect(
  device_id: String,
  protocol: RedirProtocol,
  host_port: u16,
  family: Option<IpFamily>,
  devices: State<'_, DeviceStore>,
) -> Result<(), NetError> {
  let target = console_target(&device_id, &devices)?;
  redirect::remove_redirect(&target, family.unwrap_or(IpFamily::V4), protocol, host_port).await
}

// ---------------------------------------------------------------------------
// adb forward / reverse
// ---------------------------------------------------------------------------

/// Both adb mapping directions for one device.
///
/// Returned together because a UI showing one without the other is how people
/// end up adding a forward when they needed a reverse. The two lists are also
/// fetched by two different adb calls with two different failure modes, so
/// pairing them here means one round trip from the frontend rather than two.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdbMappings {
  /// `adb forward` — host → guest.
  pub forwards: Vec<AdbMapping>,
  /// `adb reverse` — guest → host.
  pub reverses: Vec<AdbMapping>,
}

/// Every `adb forward` and `adb reverse` this device holds.
#[tauri::command]
pub async fn list_forwards(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<AdbMappings, NetError> {
  let (adb, serial) = adb_target(&device_id, &devices).await?;
  let forwards = redirect::list_forwards(&adb, &serial).await?;
  let reverses = redirect::list_reverses(&adb, &serial).await?;
  Ok(AdbMappings { forwards, reverses })
}

/// Open a port on this computer that reaches into the device.
///
/// `host_port` may be 0, which asks the operating system for a free port; the
/// number it chose comes back in `boundPort`.
#[tauri::command]
pub async fn add_forward(
  device_id: String,
  host_port: u16,
  guest_port: u16,
  devices: State<'_, DeviceStore>,
) -> Result<AdbMapping, NetError> {
  let (adb, serial) = adb_target(&device_id, &devices).await?;
  redirect::add_forward(&adb, &serial, host_port, guest_port).await
}

/// Remove an `adb forward`, named by the host port it listens on.
#[tauri::command]
pub async fn remove_forward(
  device_id: String,
  host_port: u16,
  devices: State<'_, DeviceStore>,
) -> Result<(), NetError> {
  let (adb, serial) = adb_target(&device_id, &devices).await?;
  redirect::remove_forward(&adb, &serial, host_port).await
}

/// Open a port **inside the device** that reaches a server on this computer.
///
/// This is the one that lets an app under test talk to a dev server running on
/// the host. Nothing binds on the host, so there is no host port conflict to
/// check.
#[tauri::command]
pub async fn add_reverse(
  device_id: String,
  guest_port: u16,
  host_port: u16,
  devices: State<'_, DeviceStore>,
) -> Result<AdbMapping, NetError> {
  let (adb, serial) = adb_target(&device_id, &devices).await?;
  redirect::add_reverse(&adb, &serial, guest_port, host_port).await
}

/// Remove an `adb reverse`, named by the device port it listens on.
#[tauri::command]
pub async fn remove_reverse(
  device_id: String,
  guest_port: u16,
  devices: State<'_, DeviceStore>,
) -> Result<(), NetError> {
  let (adb, serial) = adb_target(&device_id, &devices).await?;
  redirect::remove_reverse(&adb, &serial, guest_port).await
}

// ---------------------------------------------------------------------------
// DNS
// ---------------------------------------------------------------------------

/// What setting DNS did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DnsOutcome {
  /// The servers as saved, or `None` when cleared.
  pub servers: Option<Vec<String>>,
  /// Always true when the device is running. `-dns-server` is a launch flag
  /// and there is no console verb for it, so this can never be applied live.
  pub restart_required: bool,
}

/// Set, or clear, the DNS servers for one device.
///
/// Takes effect at the **next start** and never before: `-dns-server` is a
/// launch flag and the console command table has nothing that changes a
/// running emulator's resolvers. `restart_required` is how the UI knows to say
/// so instead of showing a success that changed nothing.
///
/// Accepts a comma-separated list of up to four names or addresses, which is
/// the emulator's own documented limit.
#[tauri::command]
pub async fn set_dns(
  device_id: String,
  servers: Option<String>,
  devices: State<'_, DeviceStore>,
) -> Result<DnsOutcome, NetError> {
  let parsed = match servers.as_deref().map(str::trim) {
    None | Some("") => None,
    Some(text) => Some(DnsServers::parse(text)?),
  };
  let running = console_target(&device_id, &devices).is_ok();
  let saved = settings().update(&device_id, |current| current.dns = parsed.clone())?;
  Ok(DnsOutcome {
    servers: saved.dns.as_ref().map(|dns| dns.servers.clone()),
    restart_required: running,
  })
}

// ---------------------------------------------------------------------------
// Packet capture
// ---------------------------------------------------------------------------

/// What a device's packet capture is doing.
///
/// Reads the capture file from disk as well as this app's own record, so a
/// stale record shows up as "we think it is running and nothing is being
/// written" rather than being believed.
#[tauri::command]
pub async fn capture_status(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<CaptureStatus, NetError> {
  let saved = settings().get(&device_id);
  let device = device_record(&device_id, &devices)?;
  let running_instance =
    (device.status.is_active() && device.port != 0).then_some(device.instance_id.as_str());

  // Only a record belonging to the instance that is actually up describes
  // what is running now, and a boot capture the user stopped is not running.
  let launched = saved
    .applied
    .as_ref()
    .filter(|applied| running_instance == Some(applied.instance_id.as_str()))
    .filter(|applied| saved.boot_capture_stopped.as_deref() != Some(applied.instance_id.as_str()))
    .and_then(|applied| applied.capture_from_boot.as_ref());

  // The live capture's file when one is believed to be running, otherwise the
  // boot capture's, so the UI always has the file that is being written.
  let file = saved
    .live_capture
    .as_ref()
    .map(|live| live.file.clone())
    .or_else(|| launched.cloned())
    .map(|file| PcapFile::read(file.path()));

  // A capture past the limit stops here too, for the boot capture that no
  // watcher follows.
  if running_instance.is_some()
    && file
      .as_ref()
      .is_some_and(|file| file.bytes > capture::MAX_CAPTURE_BYTES)
  {
    stop_over_limit(&device_id, &devices).await;
    return Box::pin(capture_status(device_id, devices)).await;
  }

  Ok(CaptureStatus::assemble(
    saved.live_capture.clone(),
    saved.capture_from_boot.clone(),
    running_instance,
    launched,
    file,
  ))
}

/// Start capturing this device's network traffic to a file.
///
/// Two modes, and the difference is not cosmetic:
///
/// * [`CaptureMode::Live`] starts **now**, through `network capture start`.
///   No restart. It cannot see anything that already happened.
/// * [`CaptureMode::FromBoot`] saves `-tcpdump` for the next start. It is the
///   only way to capture the boot, and it does nothing until the device is
///   restarted — which the result says outright rather than reporting a
///   success that changed nothing.
///
/// The destination must be an absolute path with no spaces in it. The console
/// splits its arguments on whitespace, so a path containing one cannot be sent
/// at all; the error explains that rather than letting the capture land
/// somewhere unexpected.
#[tauri::command]
pub async fn start_packet_capture(
  device_id: String,
  file: String,
  mode: CaptureMode,
  devices: State<'_, DeviceStore>,
) -> Result<CaptureStatus, NetError> {
  let destination = CaptureFile::new(file)?;

  match mode {
    CaptureMode::FromBoot => {
      settings().update(&device_id, |current| {
        current.capture_from_boot = Some(destination.clone());
      })?;
    }
    CaptureMode::Live => {
      let target = console_target(&device_id, &devices)?;
      // The emulator answers `KO: could not start capture: No such file or
      // directory` and names nothing, so the directory is created first.
      if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
          NetError::new(
            NetErrorKind::Invalid,
            format!("Could not create {} for the capture: {e}", parent.display()),
          )
        })?;
      }
      pool()
        .execute(
          &target,
          &Verb::NetworkCaptureStart {
            file: destination.console_arg()?,
          },
        )
        .await
        .map_err(NetError::from_console)?;
      let started = LiveCapture {
        file: destination.clone(),
        started_at: chrono::Utc::now().to_rfc3339(),
        instance_id: target.instance_id.clone(),
      };
      settings().update(&device_id, |current| {
        current.live_capture = Some(started.clone());
      })?;
      watch_size(device_id.clone(), started, target);
    }
  }

  capture_status(device_id, devices).await
}

/// Stop capturing.
///
/// For [`CaptureMode::Live`] this sends `network capture stop`, which the
/// emulator answers `OK` even when nothing was running, so it is safe to call
/// twice. For [`CaptureMode::FromBoot`] it clears the saved `-tcpdump` setting,
/// and a device running with the flag stops its capture too, through the same
/// console verb.
#[tauri::command]
pub async fn stop_packet_capture(
  device_id: String,
  mode: CaptureMode,
  devices: State<'_, DeviceStore>,
) -> Result<CaptureStatus, NetError> {
  match mode {
    CaptureMode::FromBoot => {
      let running = console_target(&device_id, &devices).ok();
      if let Some(target) = &running {
        pool()
          .execute(target, &Verb::NetworkCaptureStop)
          .await
          .map_err(NetError::from_console)?;
      }
      settings().update(&device_id, |current| {
        current.capture_from_boot = None;
        current.boot_capture_stopped = running.as_ref().map(|t| t.instance_id.clone());
      })?;
    }
    CaptureMode::Live => {
      let target = console_target(&device_id, &devices)?;
      pool()
        .execute(&target, &Verb::NetworkCaptureStop)
        .await
        .map_err(NetError::from_console)?;
      settings().update(&device_id, |current| current.live_capture = None)?;
    }
  }
  capture_status(device_id, devices).await
}

/// A file in the captures folder for a new capture of this device. The
/// folder is made when the capture starts.
#[tauri::command]
pub async fn default_capture_file(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<String, NetError> {
  let device = device_record(&device_id, &devices)?;
  let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
  Ok(
    capture::default_file(&device.display_name, &stamp)
      .to_string_lossy()
      .into_owned(),
  )
}

/// How often a live capture's size is looked at.
const SIZE_LOOK_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

/// Stop the live capture `started` when its file passes the size limit. Ends
/// when that capture is no longer the device's live capture.
fn watch_size(device_id: String, started: LiveCapture, target: ConsoleTarget) {
  tauri::async_runtime::spawn(async move {
    loop {
      tokio::time::sleep(SIZE_LOOK_EVERY).await;
      if settings().get(&device_id).live_capture.as_ref() != Some(&started) {
        return;
      }
      let size = std::fs::metadata(started.file.path()).map_or(0, |meta| meta.len());
      if size > capture::MAX_CAPTURE_BYTES {
        if let Err(error) = pool().execute(&target, &Verb::NetworkCaptureStop).await {
          log::warn!("could not stop the capture of {device_id} at its size limit: {error}");
        }
        let _ = settings().update(&device_id, |current| current.live_capture = None);
        log::info!("stopped the capture of {device_id}: it reached the size limit");
        return;
      }
    }
  });
}

/// Stop whatever capture runs on the device, because its file is too large.
async fn stop_over_limit(device_id: &str, devices: &DeviceStore) {
  let Ok(target) = console_target(device_id, devices) else {
    return;
  };
  if let Err(error) = pool().execute(&target, &Verb::NetworkCaptureStop).await {
    log::warn!("could not stop the capture of {device_id} at its size limit: {error}");
    return;
  }
  let _ = settings().update(device_id, |current| {
    current.live_capture = None;
    current.boot_capture_stopped = Some(target.instance_id.clone());
  });
}

// ---------------------------------------------------------------------------
// The launch plan
// ---------------------------------------------------------------------------

/// What starting this device now would apply, and whether that differs from
/// what is already running.
///
/// The panel that shows "these settings need a restart" is built from this.
/// Two of the four settings here are launch flags, so without it the UI would
/// have to guess, and guessing wrong means telling a user a setting is live
/// when nothing changed.
///
/// The proxy in `flags` is redacted; this is not the argv.
#[tauri::command]
pub async fn launch_settings(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<LaunchPlan, NetError> {
  let device = device_record(&device_id, &devices)?;
  let running = (device.status.is_active() && device.port != 0).then_some(device.instance_id);
  Ok(nettools::launch_plan(&device_id, running.as_deref()))
}

/// Clear every network setting a user chose for this device.
///
/// Deliberately **not** [`crate::nettools::NetSettingsStore::forget`]: the
/// record of what the running instance was started with is kept, so a device
/// that is still capturing because it was launched with `-tcpdump` keeps
/// reporting that a restart is needed. Wiping that too would make the status
/// say the device is clean while it is still writing a capture file.
///
/// Does not undo anything already applied to a running device. Stopping a
/// live capture is [`stop_packet_capture`].
#[tauri::command]
pub async fn reset_network_settings(
  device_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<LaunchPlan, NetError> {
  settings().update(&device_id, |current| {
    current.dns = None;
    current.capture_from_boot = None;
  })?;
  launch_settings(device_id, devices).await
}

// ---------------------------------------------------------------------------
// Wi-Fi
// ---------------------------------------------------------------------------

/// What Wi-Fi control this emulator build actually offers.
///
/// Read from the shipped `advancedFeatures.ini` at runtime, with no default
/// assumed for any flag: an absent flag reports `null`, never `false`.
///
/// Not one of the commands this module was asked for, but the answer is a
/// prerequisite for showing any Wi-Fi control at all — with the shipped
/// defaults on this machine there are no `wifi` console verbs, and offering
/// the buttons anyway means every one of them answers `KO: unknown command`.
#[tauri::command]
pub async fn wifi_support() -> Result<WifiSupport, NetError> {
  let sdk_root = sdk::detect_sdk().ok_or_else(|| {
    NetError::new(
      NetErrorKind::Unsupported,
      "No Android SDK was found, so the emulator's feature flags could not be read.",
    )
  })?;
  Ok(WifiSupport::from_features(
    &crate::hostcheck::features::load(&sdk_root),
  ))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::device::DeviceStatus;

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
  fn a_running_device_resolves_to_its_console_port() {
    let (store, _dir) = store_with(running());
    let target = console_target("dev-1", &store).expect("resolve");
    assert_eq!(target.port, 5554);
    assert_eq!(target.instance_id, "Pixel_8#1");
  }

  #[test]
  fn an_unknown_device_says_so_rather_than_failing_at_the_socket() {
    let (store, _dir) = store_with(running());
    let error = console_target("nope", &store).expect_err("unknown");
    assert_eq!(error.kind, NetErrorKind::DeviceUnavailable);
    assert!(error.message.contains("catalog"), "{}", error.message);
  }

  #[test]
  fn a_stopped_device_is_refused_by_name_with_the_fix_in_the_message() {
    let (store, _dir) = store_with(Device {
      status: DeviceStatus::Stopped,
      port: 0,
      ..running()
    });
    let error = console_target("dev-1", &store).expect_err("stopped");
    assert!(error.message.contains("Pixel 8"), "{}", error.message);
    assert!(error.message.contains("Start it"), "{}", error.message);
  }

  /// A record left `Running` by a crashed session can still carry port 0.
  /// Connecting to port 0 is meaningless.
  #[test]
  fn a_running_record_with_no_port_is_refused() {
    let (store, _dir) = store_with(Device {
      port: 0,
      ..running()
    });
    assert!(console_target("dev-1", &store).is_err());
  }

  #[test]
  fn a_booting_device_is_reachable_because_it_already_owns_its_port() {
    let (store, _dir) = store_with(Device {
      status: DeviceStatus::Booting,
      ..running()
    });
    assert!(console_target("dev-1", &store).is_ok());
  }

  #[test]
  fn the_paired_adb_listing_serialises_with_both_directions() {
    let json = serde_json::to_string(&AdbMappings {
      forwards: Vec::new(),
      reverses: Vec::new(),
    })
    .expect("serialize");
    assert!(json.contains("\"forwards\""), "{json}");
    assert!(json.contains("\"reverses\""), "{json}");
  }

  #[test]
  fn a_dns_outcome_reports_the_restart_the_launch_flag_needs() {
    let outcome = DnsOutcome {
      servers: Some(vec!["8.8.8.8".to_string()]),
      restart_required: true,
    };
    let json = serde_json::to_string(&outcome).expect("serialize");
    assert!(json.contains("\"restartRequired\":true"), "{json}");
  }
}
