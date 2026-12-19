//! The `adb` command surface.
//!
//! All of the real work lives in [`crate::adb`], which knows nothing about
//! Tauri or the device store. This module is only the glue: turn a device id
//! into a serial that has been **proved** to still be that device, call the
//! service layer, and hand back a serialisable result.
//!
//! # Every command is `async`
//!
//! A `#[tauri::command] pub fn` compiles to `ExecutionContext::Blocking` and
//! runs inline on the thread that dispatches IPC. One wedged `adb` call there
//! freezes the window. Every command below is an `async fn`, and every wait
//! inside them is enforced on a blocking worker by
//! [`crate::adb::capture_async`].
//!
//! # Every command re-checks who it is talking to
//!
//! A console port is a lease. The pool hands the lowest free one out first, so
//! the moment a device stops, `emulator-5554` belongs to the next device to
//! start. Before anything is sent, [`crate::adb::serial::resolve_device`] asks
//! the console at that port which AVD it is running and refuses if the answer
//! is not the device the caller named.
//!
//! The check is applied to reads as well as writes, and deliberately so.
//! `adb_pull` against a stale port copies **another device's private data** to
//! the host, and `adb_list_packages` against one shows the user an app list
//! that is not theirs. Both are wrong in a way a user cannot detect. The cost
//! is one round trip to the emulator console, which is milliseconds next to
//! everything else these commands do.
//!
//! [`adb_wait_for_device`] is the single exception, and it has to be: the whole
//! point of it is that the device is not answering yet, so there is nobody to
//! ask. It is documented as such below.

use crate::adb::forward::{self, Direction, ForwardCreated, SocketSpec};
use crate::adb::install::{self, InstallOptions, PackageFilter};
use crate::adb::parse::{
  AttachedDevice, ForwardEntry, InstallResult, PackageEntry, PackageInfo, RootOutcome,
  UnrootOutcome,
};
use crate::adb::serial::{self, Serial};
use crate::adb::shell::{self, Quoting};
use crate::adb::transfer::{self, PullOptions, PushOptions, TransferOutcome};
use crate::adb::{Adb, SHELL_TIMEOUT, WAIT_FOR_DEVICE_TIMEOUT};
use crate::device::DeviceStore;
use std::path::PathBuf;
use tauri::State;

/// Resolve a device id to an `adb` and a serial that has been proved to belong
/// to that device.
async fn target(id: &str, devices: &DeviceStore) -> Result<(Adb, Serial), String> {
  let device = devices.get(id).ok_or("Device not found")?;
  let adb = Adb::detect()?;
  let serial = serial::resolve_device(&adb, &device).await?;
  Ok((adb, serial))
}

/// Every device the adb server can currently see.
///
/// Global: it does not belong to one device, and it is the honest answer to
/// "what is actually attached", as opposed to what `devices.json` remembers.
#[tauri::command]
pub async fn adb_devices() -> Result<Vec<AttachedDevice>, String> {
  let adb = Adb::detect()?;
  Ok(adb.devices().await?)
}

/// Run a shell command on a device.
///
/// # This is a power-user surface, not an allowlist
///
/// It was a real choice, and the reasoning is worth stating because the safer
/// looking option is the worse one here.
///
/// An allowlist would have to contain, on day one, `pm`, `cmd`, `settings`,
/// `dumpsys`, `getprop`, `setprop`, `wm`, `input`, `am`, `content`, `svc`,
/// `ime`, `monkey`, `screencap`, `screenrecord`, `logcat`, `df`, `ls`, `cat`,
/// `rm`, `mkdir`, `chmod` and `run-as` — because eight features are about to
/// need exactly those. That is not an allowlist, it is a list of every shell
/// binary with the maintenance cost of a security boundary and none of the
/// benefit. Worse, a list that blocks something a feature genuinely needs gets
/// routed around, and the route around it is a second, unreviewed spawn path —
/// which is the situation this whole module was written to end.
///
/// The boundary that actually matters is a different one. Whatever runs here
/// runs **inside a disposable emulator that this app created**, as an
/// unprivileged shell user, on a VM the user can delete and rebuild in a
/// minute. There is nothing on the other side to protect: the interesting
/// assets are on the *host*, and this command cannot reach them.
///
/// So the guarantees are placed where they do some good:
///
/// - **Argument integrity.** `adb shell a b c` does not send three arguments;
///   it joins them into one line for the device's `sh` to re-split. Every
///   argument is quoted by [`crate::adb::shell::quote_arg`], so a package name
///   containing `;` is one odd package name and not two commands. `raw: true`
///   opts out, for callers that genuinely mean a pipeline, and says so.
/// - **No pty.** `-t`/`-tt` are refused. Verified on this machine: `adb shell
///   -tt screencap -p` returns 1401116 bytes of corrupt data where
///   `adb shell screencap -p` returns a 1395252-byte PNG.
/// - **The right device.** The serial is proved before the command is sent.
/// - **A deadline.** No shell command can hang the app.
///
/// Binary output does **not** belong here: this uses `adb shell` and returns
/// text. A caller wanting bytes uses [`crate::adb::shell::exec_out`].
#[tauri::command]
pub async fn adb_shell(
  id: String,
  args: Vec<String>,
  raw: bool,
  devices: State<'_, DeviceStore>,
) -> Result<ShellResult, String> {
  let (adb, serial) = target(&id, &devices).await?;
  let quoting = if raw { Quoting::Raw } else { Quoting::Quoted };
  let captured = shell::run(&adb, &serial, &args, quoting, SHELL_TIMEOUT).await?;
  Ok(ShellResult {
    exit_code: captured.code,
    stdout: captured.stdout_text(),
    stderr: captured.stderr_text(),
    truncated: captured.truncated,
  })
}

/// What a shell command produced.
///
/// `stdout` and `stderr` are kept apart, which is why this uses `adb shell` and
/// not `exec-out`: `exec-out` merges them and drops the exit code entirely.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ShellResult {
  /// The **remote** exit code. `adb shell` propagates it (verified:
  /// `adb shell "exit 7"` exits 7); `exec-out` does not.
  pub exit_code: Option<i32>,
  pub stdout: String,
  pub stderr: String,
  /// True when the output was larger than the capture ceiling.
  pub truncated: bool,
}

/// Install an APK from the host.
#[tauri::command]
pub async fn adb_install_apk(
  id: String,
  apk_path: String,
  options: Option<InstallOptions>,
  devices: State<'_, DeviceStore>,
) -> Result<InstallResult, String> {
  let (adb, serial) = target(&id, &devices).await?;
  let options = options.unwrap_or_default();
  Ok(install::install(&adb, &serial, &PathBuf::from(apk_path), &options).await?)
}

/// Remove a package.
#[tauri::command]
pub async fn adb_uninstall_package(
  id: String,
  package: String,
  keep_data: bool,
  devices: State<'_, DeviceStore>,
) -> Result<InstallResult, String> {
  let (adb, serial) = target(&id, &devices).await?;
  Ok(install::uninstall(&adb, &serial, &package, keep_data).await?)
}

/// List the packages on a device.
#[tauri::command]
pub async fn adb_list_packages(
  id: String,
  filter: Option<PackageFilter>,
  with_uid: bool,
  devices: State<'_, DeviceStore>,
) -> Result<Vec<PackageEntry>, String> {
  let (adb, serial) = target(&id, &devices).await?;
  Ok(install::list_packages(&adb, &serial, filter.unwrap_or_default(), with_uid).await?)
}

/// Describe one package.
///
/// `installed: false` is a normal answer, not an error: `dumpsys package
/// <unknown>` exits 0 and prints `Unable to find package: …`.
#[tauri::command]
pub async fn adb_package_info(
  id: String,
  package: String,
  devices: State<'_, DeviceStore>,
) -> Result<PackageInfo, String> {
  let (adb, serial) = target(&id, &devices).await?;
  Ok(install::package_info(&adb, &serial, &package).await?)
}

/// Copy a host file or directory onto the device.
#[tauri::command]
pub async fn adb_push(
  id: String,
  local_path: String,
  remote_path: String,
  options: Option<PushOptions>,
  devices: State<'_, DeviceStore>,
) -> Result<TransferOutcome, String> {
  let (adb, serial) = target(&id, &devices).await?;
  Ok(
    transfer::push(
      &adb,
      &serial,
      &PathBuf::from(local_path),
      &remote_path,
      options.unwrap_or_default(),
    )
    .await?,
  )
}

/// Copy a file or directory off the device.
#[tauri::command]
pub async fn adb_pull(
  id: String,
  remote_path: String,
  local_path: String,
  options: Option<PullOptions>,
  devices: State<'_, DeviceStore>,
) -> Result<TransferOutcome, String> {
  let (adb, serial) = target(&id, &devices).await?;
  Ok(
    transfer::pull(
      &adb,
      &serial,
      &remote_path,
      &PathBuf::from(local_path),
      options.unwrap_or_default(),
    )
    .await?,
  )
}

/// Create a port mapping.
///
/// `local` is the socket that listens on the host (for `forward`) or on the
/// device (for `reverse`), and `remote` is where traffic is sent. `tcp:0` as
/// the listening socket lets the host kernel pick a free port, and the port it
/// picked comes back in `bound_port` — the only way to avoid racing another
/// process for a fixed one.
#[tauri::command]
pub async fn adb_forward_add(
  id: String,
  local: String,
  remote: String,
  direction: Option<Direction>,
  no_rebind: bool,
  devices: State<'_, DeviceStore>,
) -> Result<ForwardCreated, String> {
  let (adb, serial) = target(&id, &devices).await?;
  let listen = SocketSpec::parse(&local)?;
  let connect = SocketSpec::parse(&remote)?;
  Ok(
    forward::add(
      &adb,
      &serial,
      direction.unwrap_or(Direction::Forward),
      &listen,
      &connect,
      no_rebind,
    )
    .await?,
  )
}

/// Remove a port mapping, named by the socket that is listening.
#[tauri::command]
pub async fn adb_forward_remove(
  id: String,
  local: String,
  direction: Option<Direction>,
  devices: State<'_, DeviceStore>,
) -> Result<(), String> {
  let (adb, serial) = target(&id, &devices).await?;
  let listen = SocketSpec::parse(&local)?;
  forward::remove(
    &adb,
    &serial,
    direction.unwrap_or(Direction::Forward),
    &listen,
  )
  .await?;
  Ok(())
}

/// The port mappings belonging to one device.
///
/// Filtered in this process, because `adb -s <serial> forward --list` returns
/// **every** device's forwards regardless of `-s` — verified on this machine,
/// including for a serial with no device behind it, which still exits 0.
#[tauri::command]
pub async fn adb_forward_list(
  id: String,
  direction: Option<Direction>,
  devices: State<'_, DeviceStore>,
) -> Result<Vec<ForwardEntry>, String> {
  let (adb, serial) = target(&id, &devices).await?;
  Ok(forward::list(&adb, &serial, direction.unwrap_or(Direction::Forward)).await?)
}

/// Restart `adbd` as root.
///
/// The result is a four-way answer and **the exit code tells you none of it**.
/// On a `google_apis_playstore` image `adb root` prints `adbd cannot run as
/// root in production builds` to stdout and exits **0**; a caller branching on
/// the status concludes the device is rooted. The answer here is
/// [`RootOutcome`], and `production_build` is a permanent property of that
/// system image rather than a transient failure.
///
/// When `adbd` really does restart, the transport disappears for a moment. This
/// waits for it to come back before returning, so the caller is never handed a
/// serial that is about to stop answering.
#[tauri::command]
pub async fn adb_root(id: String, devices: State<'_, DeviceStore>) -> Result<RootOutcome, String> {
  let (adb, serial) = target(&id, &devices).await?;
  Ok(adb.root(&serial, WAIT_FOR_DEVICE_TIMEOUT).await?)
}

/// Restart `adbd` unprivileged, waiting out the reconnection the same way.
#[tauri::command]
pub async fn adb_unroot(
  id: String,
  devices: State<'_, DeviceStore>,
) -> Result<UnrootOutcome, String> {
  let (adb, serial) = target(&id, &devices).await?;
  Ok(adb.unroot(&serial, WAIT_FOR_DEVICE_TIMEOUT).await?)
}

/// Remount the system partitions read-write. Needs root first.
///
/// Reported honestly rather than smoothed over: on the
/// `android-36/google_apis_playstore` image this fails with exit 127 and
/// `/system/bin/sh: remount: inaccessible or not found`, because current adb
/// runs `remount` **on the device** (the transport advertises `remount_shell`)
/// and that image ships no such binary.
#[tauri::command]
pub async fn adb_remount(
  id: String,
  reboot_if_needed: bool,
  devices: State<'_, DeviceStore>,
) -> Result<String, String> {
  let (adb, serial) = target(&id, &devices).await?;
  Ok(adb.remount(&serial, reboot_if_needed).await?)
}

/// Wait for a device's transport to be usable.
///
/// **The one command that does not prove the serial first**, and it cannot: the
/// device is by definition not answering yet, so there is nobody to ask which
/// AVD it is. What it waits on is the console port recorded for this device,
/// which is the best available identity until the transport exists. Callers
/// that then do something destructive must go through a command that does check
/// — every other one here does.
///
/// `adb wait-for-device` has **no timeout of its own**: told to wait for a
/// serial that will never appear it blocks until the process is killed. The
/// deadline here is what makes it usable from a UI at all.
#[tauri::command]
pub async fn adb_wait_for_device(
  id: String,
  timeout_secs: Option<u64>,
  devices: State<'_, DeviceStore>,
) -> Result<(), String> {
  let device = devices.get(&id).ok_or("Device not found")?;
  let adb = Adb::detect()?;
  let serial = Serial::for_device(&device)?;
  let timeout = timeout_secs
    .map(std::time::Duration::from_secs)
    .unwrap_or(WAIT_FOR_DEVICE_TIMEOUT);
  adb.wait_for_device(&serial, timeout).await?;
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  /// A `#[tauri::command] pub fn` runs inline on the IPC thread, so a wedged
  /// `adb` call would freeze the window. Only an `async fn` satisfies this
  /// bound; making any of these synchronous again stops the crate compiling.
  #[test]
  fn every_adb_command_is_async() {
    fn assert_async_0<F: std::future::Future>(_: fn() -> F) {}
    fn assert_async_2<A, B, F: std::future::Future>(_: fn(A, B) -> F) {}
    fn assert_async_3<A, B, C, F: std::future::Future>(_: fn(A, B, C) -> F) {}
    fn assert_async_4<A, B, C, D, F: std::future::Future>(_: fn(A, B, C, D) -> F) {}
    fn assert_async_5<A, B, C, D, E, F: std::future::Future>(_: fn(A, B, C, D, E) -> F) {}
    fn assert_async_6<A, B, C, D, E, G, F: std::future::Future>(_: fn(A, B, C, D, E, G) -> F) {}

    assert_async_0(adb_devices);
    assert_async_4(adb_shell);
    assert_async_4(adb_install_apk);
    assert_async_4(adb_uninstall_package);
    assert_async_4(adb_list_packages);
    assert_async_3(adb_package_info);
    assert_async_5(adb_push);
    assert_async_5(adb_pull);
    assert_async_6(adb_forward_add);
    assert_async_4(adb_forward_remove);
    assert_async_3(adb_forward_list);
    assert_async_2(adb_root);
    assert_async_2(adb_unroot);
    assert_async_3(adb_remount);
    assert_async_3(adb_wait_for_device);
  }

  /// The frontend sends `options` as an optional object, so every one of these
  /// has to survive being absent.
  #[test]
  fn optional_arguments_all_have_a_default() {
    assert_eq!(
      serde_json::from_str::<Option<InstallOptions>>("null").expect("parse"),
      None
    );
    assert!(!InstallOptions::default().reinstall);
    assert!(!PushOptions::default().only_if_newer);
    assert!(!PullOptions::default().preserve_metadata);
    assert_eq!(PackageFilter::default(), PackageFilter::All);
  }

  /// The frontend sends camelCase; Tauri maps it to these snake_case
  /// parameters. The direction and filter enums are the ones with a spelling
  /// that could drift, so they are pinned here.
  #[test]
  fn the_enum_spellings_the_frontend_sends_are_accepted() {
    assert_eq!(
      serde_json::from_str::<Direction>("\"forward\"").expect("parse"),
      Direction::Forward
    );
    assert_eq!(
      serde_json::from_str::<Direction>("\"reverse\"").expect("parse"),
      Direction::Reverse
    );
    for (json, expected) in [
      ("\"all\"", PackageFilter::All),
      ("\"third_party\"", PackageFilter::ThirdParty),
      ("\"system\"", PackageFilter::System),
      ("\"disabled\"", PackageFilter::Disabled),
      ("\"enabled\"", PackageFilter::Enabled),
    ] {
      assert_eq!(
        serde_json::from_str::<PackageFilter>(json).expect(json),
        expected
      );
    }
  }

  /// The shape the frontend receives from `adb_shell`. Kept apart on purpose:
  /// `exec-out` would merge the two streams and lose the exit code.
  #[test]
  fn a_shell_result_serialises_with_both_streams_and_the_remote_status() {
    let json = serde_json::to_value(ShellResult {
      exit_code: Some(7),
      stdout: "out".to_string(),
      stderr: "err".to_string(),
      truncated: false,
    })
    .expect("encode");
    assert_eq!(json["exit_code"], 7);
    assert_eq!(json["stdout"], "out");
    assert_eq!(json["stderr"], "err");
    assert_eq!(json["truncated"], false);
  }
}
