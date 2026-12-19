//! Snapshots and boot policy.
//!
//! The emulator can save and load named snapshots. This module exposes that
//! as checkpoints a user can make, choose to boot from, delete, export and
//! import.
//!
//! # The shape
//!
//! - [`policy`] decides what a launch actually does. [`BootPolicy`] is the
//!   per-device choice (cold / Quick Boot / a named checkpoint) and
//!   [`LaunchPlan`] turns it into the exact argv the emulator gets, applying
//!   the constraints below rather than trusting the caller to remember them.
//! - [`store`] reads snapshots. Both sources: the live console for a running
//!   device, and the AVD's own `snapshots/` directory for a stopped one, so
//!   the list is never empty just because the device is off.
//! - [`portable`] exports a snapshot to a single file and refuses to import
//!   one into an AVD it cannot boot on.
//!
//! Every parser, planner and validator here is pure and unit-tested. The IO
//! that wraps them is thin on purpose.
//!
//! # Verified against
//!
//! Android emulator **36.2.12.0** (`build_id 14214601`), platform-tools
//! **36.0.0**, and three real AVDs on this machine. The facts below were
//! captured from those binaries, not recalled.
//!
//! ## Snapshots and `-read-only` are mutually exclusive
//!
//! `emulator -help-all` describes `-read-only` as
//!
//! ```text
//! -read-only   allow running multiple instances of emulators on the same AVD,
//!              but cannot save snapshot.
//! ```
//!
//! and the console answers `KO: ... is disabled because "-read-only" was
//! specified` to `avd snapshot save|load|del`. A read-only fan-out clone
//! therefore has no snapshot controls *at all*, and that is encoded in
//! [`SnapshotAvailability`](policy::SnapshotAvailability) rather than left in a
//! doc comment for a UI author to miss.
//!
//! ## The on-disk layout
//!
//! `<avd>.avd/snapshots/<name>/`, holding `snapshot.pb`, `ram.bin`,
//! `hardware.ini`, `textures.bin`, `compatible.pb` and `screenshot.png`.
//! Confirmed on all three local AVDs. The Quick Boot snapshot is
//! `default_boot` — note the underscore; `emulator -help-snapshot` prints
//! `default-boot` with a hyphen, and the hyphen form does not exist on disk.
//!
//! ## An AVD's directory is not `<avd name>.avd`
//!
//! `~/.android/avd/Pixel_9a.ini` on this machine contains
//! `path=/Users/user/.android/avd/Pixel_9a_2.avd`. The name and the directory
//! are independent, and the running emulator confirmed it: `avd name` answered
//! `Pixel_9a` while `avd snapshotspath` answered
//! `/Users/user/.android/avd/Pixel_9a_2.avd/snapshots`. Anything that
//! string-concatenates `<name>.avd` reads the wrong AVD's snapshots. See
//! [`store::resolve_avd_dir`].

pub mod archive;
pub mod invalidate;
pub mod policy;
pub mod portable;
pub mod qcow2;
pub mod store;

use serde::{Deserialize, Serialize};

// Re-exported because `device.rs`, `emulator.rs` and the command layer name
// these directly. Everything else keeps its module path, so a reader can tell
// `snapshot::store::ConsoleRow` from `snapshot::portable::Mismatch` at a glance.
pub use policy::{BootPolicy, LaunchPlan, Loadable, SnapshotAvailability};
pub use store::Snapshot;

/// The Quick Boot snapshot's name on disk.
///
/// Underscore, not hyphen: `emulator -help-snapshot` says the default snapshot
/// is `default-boot`, but every snapshot directory on this machine — and the
/// `TAG` column of the console's own `avd snapshot list` — says `default_boot`.
/// Disk wins.
pub const QUICKBOOT_SNAPSHOT: &str = "default_boot";

/// How long a console snapshot verb may take. A save writes the whole RAM
/// image, which is minutes for a large guest on a slow disk. The console's
/// default 30 s reported a timeout while the save went on.
pub const VERB_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

/// What went wrong, in a form the UI can branch on rather than a sentence it
/// has to pattern-match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SnapshotErrorKind {
  /// No snapshot by that name, on disk or in the console's list.
  NotFound,
  /// The device is running as a read-only clone, so the emulator refuses every
  /// snapshot operation. Not recoverable without restarting it writable.
  ReadOnly,
  /// The device must be running for this and is not.
  NotRunning,
  /// The device must be stopped for this and is running.
  Running,
  /// The emulator or its console understood the request and said no. The
  /// message is its own words.
  Refused,
  /// A filesystem operation failed.
  Io,
  /// An archive cannot be imported into this AVD. The message names every
  /// mismatch.
  Incompatible,
  /// The argument was rejected before anything was attempted.
  Invalid,
  /// This emulator build cannot do it.
  Unsupported,
}

/// A snapshot failure: a kind to branch on, and a sentence naming what was
/// attempted, on which device, and what the tool said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotError {
  pub kind: SnapshotErrorKind,
  pub message: String,
}

impl SnapshotError {
  pub fn new(kind: SnapshotErrorKind, message: impl Into<String>) -> Self {
    Self {
      kind,
      message: message.into(),
    }
  }

  pub fn not_found(name: &str, device: &str) -> Self {
    Self::new(
      SnapshotErrorKind::NotFound,
      format!("{device} has no snapshot named \"{name}\"."),
    )
  }

  pub fn io(action: &str, path: &std::path::Path, error: &std::io::Error) -> Self {
    Self::new(
      SnapshotErrorKind::Io,
      format!("Could not {action} {}: {error}", path.display()),
    )
  }

  pub fn invalid(message: impl Into<String>) -> Self {
    Self::new(SnapshotErrorKind::Invalid, message)
  }
}

impl std::fmt::Display for SnapshotError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.message)
  }
}

impl std::error::Error for SnapshotError {}

impl From<crate::console::ConsoleError> for SnapshotError {
  /// Carry the console's own words across, and map its kinds onto ours.
  ///
  /// The one that matters is a `KO:` naming `-read-only`: that is not a
  /// generic refusal, it is the mutual exclusion, and the UI has to stop
  /// offering snapshot controls rather than show a red toast.
  fn from(error: crate::console::ConsoleError) -> Self {
    use crate::console::ConsoleErrorKind as C;
    let kind = match error.kind {
      C::Refused if mentions_read_only(&error.message) => SnapshotErrorKind::ReadOnly,
      C::Refused => SnapshotErrorKind::Refused,
      C::Unsupported => SnapshotErrorKind::Unsupported,
      C::Invalid => SnapshotErrorKind::Invalid,
      _ => SnapshotErrorKind::NotRunning,
    };
    Self::new(kind, error.message)
  }
}

/// True when a console refusal is the read-only mutual exclusion.
///
/// The emulator's text is
/// `KO: Snapshot save is disabled because "-read-only" was specified`, so the
/// distinguishing token is `read-only` inside a refusal. Matched
/// case-insensitively and without the quotes, because the same sentence is
/// produced for `save`, `load` and `del` and the quoting has changed between
/// builds.
fn mentions_read_only(message: &str) -> bool {
  let lower = message.to_ascii_lowercase();
  lower.contains("read-only") || lower.contains("read only")
}

#[cfg(test)]
mod tests {
  use super::{QUICKBOOT_SNAPSHOT, SnapshotError, SnapshotErrorKind, mentions_read_only};
  use crate::console::{ConsoleError, ConsoleErrorKind};

  #[test]
  fn the_quickboot_snapshot_uses_the_on_disk_spelling() {
    // `-help-snapshot` says "default-boot"; every real snapshots/ directory
    // and the console's own list say "default_boot".
    assert_eq!(QUICKBOOT_SNAPSHOT, "default_boot");
  }

  #[test]
  fn a_read_only_refusal_is_recognised_from_the_emulators_own_sentence() {
    assert!(mentions_read_only(
      "Snapshot save is disabled because \"-read-only\" was specified"
    ));
    assert!(mentions_read_only(
      "Snapshot load is disabled because -read-only was specified"
    ));
    assert!(!mentions_read_only("unknown command, try 'help'"));
  }

  #[test]
  fn a_read_only_console_refusal_becomes_the_read_only_kind_not_a_generic_one() {
    // The UI has to hide snapshot controls for this device, not retry.
    let error: SnapshotError = ConsoleError::new(
      ConsoleErrorKind::Refused,
      "Snapshot save is disabled because \"-read-only\" was specified",
    )
    .into();
    assert_eq!(error.kind, SnapshotErrorKind::ReadOnly);
    assert!(error.message.contains("-read-only"));
  }

  #[test]
  fn an_ordinary_console_refusal_stays_a_refusal() {
    let error: SnapshotError =
      ConsoleError::new(ConsoleErrorKind::Refused, "Snapshot not found").into();
    assert_eq!(error.kind, SnapshotErrorKind::Refused);
  }

  #[test]
  fn an_unreachable_console_reads_as_not_running() {
    let error: SnapshotError =
      ConsoleError::new(ConsoleErrorKind::Unreachable, "Pixel 8 is not running").into();
    assert_eq!(error.kind, SnapshotErrorKind::NotRunning);
  }

  #[test]
  fn errors_name_the_device_and_the_snapshot() {
    let error = SnapshotError::not_found("clean-login", "Pixel 8");
    assert!(error.message.contains("clean-login"), "{}", error.message);
    assert!(error.message.contains("Pixel 8"), "{}", error.message);
  }

  #[test]
  fn an_error_serialises_with_a_kind_the_frontend_can_branch_on() {
    let json = serde_json::to_string(&SnapshotError::new(
      SnapshotErrorKind::ReadOnly,
      "read-only clone",
    ))
    .expect("serialize");
    assert!(json.contains("\"kind\":\"readOnly\""), "{json}");
  }
}
