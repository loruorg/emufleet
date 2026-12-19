//! Device serials, and proving one still belongs to the device you meant.
//!
//! # Why a resolver exists at all
//!
//! Everywhere else in this crate an adb serial is built as `emulator-<port>`
//! from the console port persisted in `devices.json`. That port is a *lease*,
//! not an identity: the pool hands the lowest free port out first, so the
//! moment a device stops, `emulator-5554` is the next device's serial. A
//! command that reads a stale record and fires at `emulator-5554` reaches a
//! stranger's emulator — and unlike a status probe, the operations this module
//! now serves are destructive. `adb -s emulator-5554 uninstall com.foo` aimed
//! at the wrong device is silent, immediate and unrecoverable.
//!
//! `emulator.rs` already learned this for `stop_device`, where the fix was to
//! ask the console who it is before killing it. [`resolve_for_avd`] is the same
//! proof, generalised: ask `adb -s <serial> emu avd name`, compare it with the
//! AVD the caller expects, and refuse with a typed error otherwise.
//!
//! The check costs one round trip against the emulator console. It is cheap
//! next to an install and mandatory before anything destructive.

use super::parse;
use super::{Adb, QUICK_TIMEOUT};
use crate::device::Device;
use crate::emulator::avd_names_match;
use crate::runtime::port_pool;
use std::fmt;

/// Why a serial could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SerialError {
  /// Nothing was given.
  Empty,
  /// The device record has no console port, so it is not running and there is
  /// no serial to build.
  NotRunning { device: String },
  /// The console did not answer at all. Either nothing is on that port or what
  /// is there is not an emulator.
  Silent { serial: String },
  /// The console answered, and it is somebody else. **This is the one that
  /// matters**: the port was reused between the record being written and the
  /// command running.
  WrongAvd {
    serial: String,
    expected: String,
    found: String,
  },
}

impl fmt::Display for SerialError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Empty => write!(f, "No device serial was given."),
      Self::NotRunning { device } => write!(
        f,
        "{device} is not running, so there is no device to talk to."
      ),
      Self::Silent { serial } => write!(
        f,
        "Nothing answered on {serial}. The emulator is not running, or it has already stopped."
      ),
      Self::WrongAvd {
        serial,
        expected,
        found,
      } => write!(
        f,
        "{serial} is now running {found}, not {expected}. The console port was reused; nothing \
         was done."
      ),
    }
  }
}

impl std::error::Error for SerialError {}

/// Commands hand the frontend a string, so this is the one conversion they need.
impl From<SerialError> for String {
  fn from(error: SerialError) -> Self {
    error.to_string()
  }
}

/// A validated adb device serial.
///
/// A newtype rather than a `String` so a serial cannot be assembled by string
/// concatenation at a call site. There are exactly two constructors, and both
/// derive the serial from a console port the port pool handed out, so an
/// arbitrary string can never become one.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Serial(String);

impl Serial {
  /// The serial an emulator on this console port answers to.
  ///
  /// Built through [`port_pool::serial_for`] so there is exactly one definition
  /// of the `emulator-<port>` shape in the crate.
  pub fn for_console_port(console_port: u16) -> Self {
    Self(port_pool::serial_for(console_port))
  }

  /// The serial for a device record, or [`SerialError::NotRunning`] when the
  /// record holds no port.
  ///
  /// A stopped device has `port == 0` — [`crate::device::set_stopped`] clears
  /// it precisely so no later call can aim at whatever has since taken it — so
  /// `emulator-0` can never be built by accident.
  pub fn for_device(device: &Device) -> Result<Self, SerialError> {
    if device.port == 0 {
      return Err(SerialError::NotRunning {
        device: device.display_name.clone(),
      });
    }
    Ok(Self::for_console_port(device.port))
  }

  pub fn as_str(&self) -> &str {
    &self.0
  }
}

impl fmt::Display for Serial {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

/// What the console said it is running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ownership {
  /// The console answered with the AVD we expected.
  Ours,
  /// The console answered with someone else's AVD.
  Foreign(String),
  /// Nothing answered.
  Silent,
}

/// Decide ownership from a console reply. Pure, so the decision is testable
/// without an emulator.
///
/// Name comparison is [`crate::emulator::avd_names_match`], which ignores case
/// and the `-`/`_` distinction. The emulator is free to normalise the name it
/// reports, and a strict comparison would refuse to act on a device we really
/// do own — the failure mode that leaves a user unable to stop their own
/// emulator.
pub fn ownership(expected_avd: &str, reported: Option<&str>) -> Ownership {
  match reported {
    None => Ownership::Silent,
    Some(name) if avd_names_match(expected_avd, name) => Ownership::Ours,
    Some(name) => Ownership::Foreign(name.to_string()),
  }
}

/// Turn an [`Ownership`] into the error a caller should return. Pure.
pub fn ownership_error(
  serial: &Serial,
  expected_avd: &str,
  ownership: Ownership,
) -> Result<(), SerialError> {
  match ownership {
    Ownership::Ours => Ok(()),
    Ownership::Silent => Err(SerialError::Silent {
      serial: serial.as_str().to_string(),
    }),
    Ownership::Foreign(found) => Err(SerialError::WrongAvd {
      serial: serial.as_str().to_string(),
      expected: expected_avd.to_string(),
      found,
    }),
  }
}

/// Ask the emulator console which AVD it is running.
///
/// `adb -s <serial> emu avd name` answers with the name and an `OK`, both
/// CRLF-terminated (captured with `cat -v`: `Pixel_9a^M` / `OK^M`). A refused
/// command answers `KO: <reason>`, and a serial with nothing behind it fails
/// with `error: could not connect to TCP port 9999: Connection refused`.
pub async fn console_avd_name(adb: &Adb, serial: &Serial) -> Option<String> {
  let captured = adb
    .run(serial, &["emu", "avd", "name"], QUICK_TIMEOUT)
    .await
    .ok()?;
  if !captured.success() {
    return None;
  }
  parse::parse_emu_avd_name(&captured.stdout_text())
}

/// Confirm a serial still belongs to the AVD the caller expects.
///
/// **Call this before anything destructive.** A persisted console port is a
/// lease that the pool re-issues the moment a device stops, so a record read a
/// second ago can already name a different emulator.
pub async fn resolve_for_avd(
  adb: &Adb,
  serial: &Serial,
  expected_avd: &str,
) -> Result<(), SerialError> {
  let reported = console_avd_name(adb, serial).await;
  ownership_error(
    serial,
    expected_avd,
    ownership(expected_avd, reported.as_deref()),
  )
}

/// The serial for a device record, proven to still be that device.
///
/// The one call an operation should make: it refuses a stopped record, builds
/// the serial from its port, and confirms the console at that port is the AVD
/// the record names.
pub async fn resolve_device(adb: &Adb, device: &Device) -> Result<Serial, SerialError> {
  let serial = Serial::for_device(device)?;
  resolve_for_avd(adb, &serial, &device.avd_name).await?;
  Ok(serial)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::device::Device;

  fn device(port: u16, avd: &str) -> Device {
    Device {
      id: "a".to_string(),
      display_name: "My Pixel".to_string(),
      avd_name: avd.to_string(),
      port,
      ..Device::default()
    }
  }

  /// The two constructors are the only way to build one, and both derive the
  /// serial from a console port. There is no path from an arbitrary string to a
  /// `Serial`, which is what makes the newtype worth having.
  #[test]
  fn a_console_port_becomes_the_serial_the_emulator_answers_to() {
    let serial = Serial::for_console_port(5554);
    assert_eq!(serial.as_str(), "emulator-5554");
    assert_eq!(serial.to_string(), "emulator-5554");
    assert_eq!(Serial::for_console_port(5556).as_str(), "emulator-5556");
  }

  /// `set_stopped` zeroes the port precisely so nothing can aim at whatever has
  /// since taken it. `emulator-0` must therefore be unbuildable from a record.
  #[test]
  fn a_stopped_record_yields_no_serial_at_all() {
    let error = Serial::for_device(&device(0, "emufleet_a")).expect_err("stopped");
    assert_eq!(
      error,
      SerialError::NotRunning {
        device: "My Pixel".to_string()
      }
    );
    assert!(error.to_string().contains("My Pixel"));
  }

  #[test]
  fn a_running_record_yields_its_serial() {
    let serial = Serial::for_device(&device(5556, "emufleet_a")).expect("running");
    assert_eq!(serial.as_str(), "emulator-5556");
  }

  #[test]
  fn a_console_naming_our_avd_is_ours() {
    assert_eq!(ownership("emufleet_a", Some("emufleet_a")), Ownership::Ours);
  }

  /// The emulator normalises the name it reports, so a strict comparison would
  /// refuse to act on a device we really do own.
  #[test]
  fn case_and_dash_differences_still_count_as_ours() {
    assert_eq!(ownership("emufleet-a", Some("EmuFleet_A")), Ownership::Ours);
  }

  #[test]
  fn a_console_naming_another_avd_is_foreign() {
    assert_eq!(
      ownership("emufleet_a", Some("someone_elses_avd")),
      Ownership::Foreign("someone_elses_avd".to_string())
    );
  }

  #[test]
  fn a_silent_console_is_neither_ours_nor_foreign() {
    assert_eq!(ownership("emufleet_a", None), Ownership::Silent);
  }

  /// The failure this module exists to prevent, spelled out in the message the
  /// user sees: the port moved on, and nothing was done.
  #[test]
  fn a_reused_port_is_refused_with_both_names() {
    let serial = Serial::for_console_port(5554);
    let error = ownership_error(
      &serial,
      "emufleet_a",
      Ownership::Foreign("emufleet_b".to_string()),
    )
    .expect_err("must refuse");
    assert_eq!(
      error,
      SerialError::WrongAvd {
        serial: "emulator-5554".to_string(),
        expected: "emufleet_a".to_string(),
        found: "emufleet_b".to_string(),
      }
    );
    let message = error.to_string();
    assert!(message.contains("emufleet_a"), "{message}");
    assert!(message.contains("emufleet_b"), "{message}");
    assert!(message.contains("nothing"), "{message}");
  }

  #[test]
  fn a_silent_console_produces_a_silent_error() {
    let serial = Serial::for_console_port(5554);
    let error = ownership_error(&serial, "emufleet_a", Ownership::Silent).expect_err("refuse");
    assert_eq!(
      error,
      SerialError::Silent {
        serial: "emulator-5554".to_string()
      }
    );
    assert!(ownership_error(&serial, "emufleet_a", Ownership::Ours).is_ok());
  }

  #[test]
  fn every_serial_error_says_something_a_user_can_act_on() {
    let messages = [
      SerialError::Empty.to_string(),
      SerialError::NotRunning {
        device: "My Pixel".to_string(),
      }
      .to_string(),
      SerialError::Silent {
        serial: "emulator-5554".to_string(),
      }
      .to_string(),
    ];
    for message in messages {
      assert!(!message.is_empty());
      assert!(
        message.ends_with('.'),
        "{message:?} should read as a sentence"
      );
    }
  }
}
