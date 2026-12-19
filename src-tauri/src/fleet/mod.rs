//! Cloning, multi-instance fan-out and batch fleet operations.
//!
//! This is the layer that turns a list of devices into a *fleet*: copy one AVD
//! into many, run many emulators from one AVD, and drive an operation across a
//! selection of them without one failure taking the rest down.
//!
//! # The three subsystems
//!
//! - [`clone`] copies an AVD directory into a new device with its own uuid,
//!   its own `emufleet_<uuid>` name and its own userdata. The copy is
//!   byte-for-byte apart from four things: the stale lock files are not copied,
//!   `AvdId` and `avd.ini.displayname` are rewritten in `config.ini`, and the
//!   pointer `.ini`'s `path=` is repointed at the new directory. Everything
//!   else in both files survives, because both edits go through
//!   [`crate::avd::ini::IniFile`], which round trips unknown keys, comments and
//!   line endings unchanged.
//! - [`instances`] runs N emulators from ONE AVD. The first instance is
//!   writable and is the device's own record; every later one adds
//!   `-read-only`, which the emulator's help describes as
//!   `allow running multiple instances of emulators on the same AVD, but
//!   cannot save snapshot.` That second clause is not advice, it is a hard
//!   constraint, and it is encoded in [`instances::SnapshotSupport`] so a
//!   read-only instance can never be offered a snapshot control.
//! - [`batch`] runs one operation across a selected set of devices with bounded
//!   concurrency, a progress event per device, a cancel, and a report that
//!   names every device that failed and what the tool said.
//!
//! # What was verified, and how
//!
//! Every emulator flag used here was read out of this machine's own
//! `emulator -help-all` (Android emulator 36.2.12.0), quoted verbatim at its
//! use site:
//!
//! ```text
//! -read-only              allow running multiple instances of emulators on the same AVD, but cannot save snapshot.
//! -id <name>              assign an id to this virtual device (separate from the avd name)
//! -ports <consoleport>,<adbport>   TCP ports used for the console and adb bridge
//! -wifi-mac-address <mac address>  Override the mac address of the wlan0 interface in AVD. This option
//!                         only applies to situation where AVD is loaded from snapshot using read-only
//!                         mode. Example: -wifi-mac-address 00:11:22:33:44:55.
//! ```
//!
//! and `emulator -help-id` adds the sentence this whole subsystem rests on:
//! `This can be useful when running multiple clones of the same device.`
//!
//! The lock-file format was read off live AVDs on this machine rather than
//! guessed. See [`instances::parse_lock_pid`].
//!
//! # What this module does not own
//!
//! `emulator.rs`, `device.rs`, `runtime/` and `avd_manager.rs` belong to other
//! parts of the app. Ports come from [`crate::runtime::port_pool`] through
//! [`crate::emulator::EmulatorStore`], child processes are tracked in that
//! store's `processes` map (which is keyed by **instance id**, confirmed by
//! reading it, so N instances of one AVD each get their own entry), and every
//! spawn goes through [`crate::runtime::proc::hidden_command`].

pub mod batch;
pub mod clone;
pub mod instances;

use serde::Serialize;
use tauri::{AppHandle, Emitter};

/// Progress event for a clone. One per phase change and one per progress tick.
pub const EVENT_CLONE_PROGRESS: &str = "fleet-clone-progress";
/// Progress event for a batch. One per device state change.
pub const EVENT_BATCH_PROGRESS: &str = "fleet-batch-progress";
/// Emitted when a fan-out instance starts or stops, so a tile grid can update
/// without polling.
pub const EVENT_INSTANCE_CHANGED: &str = "fleet-instance-changed";

/// What went wrong, in a form the UI can branch on.
///
/// Typed rather than a bare string for the same reason [`crate::adb::AdbError`]
/// is: several of these need different treatment. `Busy` means "try again once
/// the device is stopped" and is recoverable by the user; `LockHeld` means
/// another process owns the AVD and nothing here should touch it; `Cancelled`
/// is not a failure at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FleetErrorKind {
  /// No device with that id.
  UnknownDevice,
  /// The device is running (or still holds a process) and the operation needs
  /// it stopped.
  Busy,
  /// The AVD directory is locked by a live process that is not ours.
  LockHeld,
  /// A caller-supplied argument was rejected before anything was touched.
  Rejected,
  /// The filesystem refused.
  Io,
  /// A subprocess or the emulator console refused.
  Tool,
  /// The user asked for it to stop.
  Cancelled,
  /// No Android SDK, so there is nothing to launch or talk to.
  NoSdk,
}

/// A fleet failure: a kind to branch on and a sentence to show.
///
/// The sentence is required to name what was attempted and on which device.
/// "failed" is not an error message, and every constructor below takes the
/// pieces that make it specific.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetError {
  pub kind: FleetErrorKind,
  pub message: String,
}

impl FleetError {
  pub fn new(kind: FleetErrorKind, message: impl Into<String>) -> Self {
    Self {
      kind,
      message: message.into(),
    }
  }

  pub fn unknown_device(id: &str) -> Self {
    Self::new(
      FleetErrorKind::UnknownDevice,
      format!("There is no device with the id {id} in the catalog."),
    )
  }

  pub fn busy(display_name: &str, attempted: &str) -> Self {
    Self::new(
      FleetErrorKind::Busy,
      format!("{display_name} is running, so it cannot be {attempted}. Stop it and try again."),
    )
  }

  pub fn rejected(message: impl Into<String>) -> Self {
    Self::new(FleetErrorKind::Rejected, message)
  }

  pub fn io(message: impl Into<String>) -> Self {
    Self::new(FleetErrorKind::Io, message)
  }

  pub fn tool(message: impl Into<String>) -> Self {
    Self::new(FleetErrorKind::Tool, message)
  }

  pub fn no_sdk() -> Self {
    Self::new(
      FleetErrorKind::NoSdk,
      "No Android SDK detected. Finish setup before running fleet operations.",
    )
  }

  pub fn cancelled(what: &str) -> Self {
    Self::new(
      FleetErrorKind::Cancelled,
      format!("{what} was cancelled. Nothing further was changed."),
    )
  }

  pub fn is_cancelled(&self) -> bool {
    self.kind == FleetErrorKind::Cancelled
  }
}

impl std::fmt::Display for FleetError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.message)
  }
}

impl std::error::Error for FleetError {}

impl From<FleetError> for String {
  fn from(error: FleetError) -> Self {
    error.message
  }
}

/// Publish an event, logging rather than failing when there is no window to
/// receive it. A progress event that cannot be delivered must never abort the
/// work it was describing.
pub fn emit<P: Serialize + Clone>(app: Option<&AppHandle>, event: &str, payload: &P) {
  if let Some(app) = app
    && let Err(e) = app.emit(event, payload)
  {
    log::warn!("could not emit {event}: {e}");
  }
}

#[cfg(test)]
mod tests {
  use super::{FleetError, FleetErrorKind};

  #[test]
  fn every_message_names_the_device_and_what_was_attempted() {
    let busy = FleetError::busy("My Pixel", "cloned");
    assert_eq!(busy.kind, FleetErrorKind::Busy);
    assert!(busy.message.contains("My Pixel"), "{busy}");
    assert!(busy.message.contains("cloned"), "{busy}");
    assert!(busy.message.contains("Stop it"), "{busy}");

    let unknown = FleetError::unknown_device("abc-123");
    assert!(unknown.message.contains("abc-123"), "{unknown}");
  }

  #[test]
  fn a_cancellation_is_distinguishable_from_a_failure() {
    let cancelled = FleetError::cancelled("The clone");
    assert!(cancelled.is_cancelled());
    assert!(!FleetError::io("disk full").is_cancelled());
    assert!(cancelled.message.contains("cancelled"), "{cancelled}");
  }

  #[test]
  fn the_wire_shape_carries_a_kind_the_frontend_can_branch_on() {
    let json = serde_json::to_string(&FleetError::busy("My Pixel", "wiped")).expect("serialize");
    assert!(json.contains("\"kind\":\"busy\""), "{json}");
    assert!(json.contains("My Pixel"), "{json}");
  }

  #[test]
  fn an_error_converts_to_the_string_a_plain_command_returns() {
    let text: String = FleetError::no_sdk().into();
    assert!(text.contains("No Android SDK"), "{text}");
  }

  #[test]
  fn the_event_names_are_the_ones_the_ui_subscribes_to() {
    assert_eq!(super::EVENT_CLONE_PROGRESS, "fleet-clone-progress");
    assert_eq!(super::EVENT_BATCH_PROGRESS, "fleet-batch-progress");
    assert_eq!(super::EVENT_INSTANCE_CHANGED, "fleet-instance-changed");
  }
}
