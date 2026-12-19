//! What a launch actually does, and how a snapshot is checked before it is
//! trusted.
//!
//! `emulator.rs` used to hard-code `-no-snapshot-save` and `-no-snapshot-load`
//! on every single start, so every start was a 30-60 second cold boot and the
//! emulator's best feature was unreachable. That pair of lines becomes
//! [`LaunchPlan::args`], driven by a per-device [`BootPolicy`].
//!
//! Everything in this module is pure. It builds argv, it parses tool output,
//! and it decides what is allowed; it never spawns anything.

use crate::avd::ini::IniFile;
use serde::{Deserialize, Serialize};

/// How a device boots.
///
/// Serialised as a tagged union so the TypeScript mirror is a discriminated
/// union and an unknown mode fails at the IPC boundary instead of silently
/// becoming a cold boot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum BootPolicy {
  /// A full boot every time, saving nothing on exit.
  ///
  /// The default, and deliberately so: it is exactly what the hard-coded flags
  /// did before this module existed, so an existing `devices.json` keeps its
  /// current behaviour when the new field is defaulted in. It is also the only
  /// policy that is reproducible — every start begins from the same state,
  /// which is what a fleet running tests actually wants.
  #[default]
  ColdBoot,
  /// Load the Quick Boot snapshot if there is one, and save back to it on
  /// exit. This is the emulator's own default behaviour, which is why it adds
  /// no flags at all.
  QuickBoot,
  /// Boot from a named checkpoint, and never write back to it.
  #[serde(rename_all = "camelCase")]
  NamedSnapshot { name: String },
}

impl BootPolicy {
  /// The snapshot this policy boots from, if it names one.
  pub fn snapshot_name(&self) -> Option<&str> {
    match self {
      Self::NamedSnapshot { name } => Some(name),
      _ => None,
    }
  }
}

/// Why a requested policy could not be honoured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Downgrade {
  /// The device runs as a read-only fan-out clone, and the emulator refuses
  /// every snapshot operation under `-read-only`.
  ReadOnlyClone,
  /// A factory reset is pending. Restoring saved state would undo the wipe.
  PendingWipe,
  /// The checkpoint name could not be put on a command line safely.
  InvalidSnapshotName,
}

/// The exact launch arguments a device's boot policy produces, plus what was
/// actually decided and why.
///
/// The UI shows `effective` and `downgraded_because` so a user is never
/// surprised by a cold boot they did not ask for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchPlan {
  pub requested: BootPolicy,
  pub effective: BootPolicy,
  pub read_only: bool,
  pub wipe_data: bool,
  pub downgraded_because: Option<Downgrade>,
  args: Vec<String>,
}

impl Default for LaunchPlan {
  /// A plan that reproduces the behaviour `emulator.rs` had before this module
  /// existed, so a caller that has not been updated is not silently changed.
  fn default() -> Self {
    Self::new(&BootPolicy::ColdBoot, false, false)
  }
}

impl LaunchPlan {
  /// Decide what a launch will do.
  ///
  /// `read_only` and `wipe_data` are constraints, not preferences: either one
  /// forces a cold boot, and the reason is recorded rather than applied
  /// silently.
  pub fn new(requested: &BootPolicy, read_only: bool, wipe_data: bool) -> Self {
    // Order matters only for which reason is reported when both apply, and
    // read-only is the more fundamental of the two: it is a property of how
    // the device runs, not a one-shot request.
    let downgraded_because = if read_only && !matches!(requested, BootPolicy::ColdBoot) {
      Some(Downgrade::ReadOnlyClone)
    } else if wipe_data && !matches!(requested, BootPolicy::ColdBoot) {
      Some(Downgrade::PendingWipe)
    } else if let BootPolicy::NamedSnapshot { name } = requested
      && validate_snapshot_name(name).is_err()
    {
      Some(Downgrade::InvalidSnapshotName)
    } else {
      None
    };

    let effective = if downgraded_because.is_some() {
      BootPolicy::ColdBoot
    } else {
      requested.clone()
    };

    let mut args: Vec<String> = Vec::new();
    match &effective {
      BootPolicy::ColdBoot => {
        // Both halves. `-no-snapshot-load` alone would still overwrite the
        // Quick Boot snapshot on exit, so a "cold boot" would quietly destroy
        // the saved state a later Quick Boot depends on.
        args.push("-no-snapshot-load".to_string());
        args.push("-no-snapshot-save".to_string());
      }
      BootPolicy::QuickBoot => {
        // Nothing. Quick Boot *is* the emulator's default: it loads
        // `default_boot` when present and saves back to it on exit. Passing
        // `-snapshot default_boot` explicitly would be equivalent but would
        // also break the `-wipe-data` interaction, so the empty set is both
        // simpler and safer.
      }
      BootPolicy::NamedSnapshot { name } => {
        args.push("-snapshot".to_string());
        args.push(name.clone());
        // A checkpoint is a checkpoint. `-snapshot <name>` is documented as
        // the snapshot "for auto-start and auto-save", so without this the
        // emulator would write the session's state back over the checkpoint on
        // every exit and the thing the user saved would be gone.
        args.push("-no-snapshot-save".to_string());
        // `-help-snapshot` says that if the named snapshot does not exist the
        // emulator "will perform a full boot" — silently. A user who picked
        // "signed-in" and got a factory-fresh boot with no error is worse off
        // than one whose device refused to start, because the first failure is
        // invisible and the second is a message. `-force-snapshot-load` makes
        // the emulator exit instead.
        args.push("-force-snapshot-load".to_string());
      }
    }
    if wipe_data {
      args.push("-wipe-data".to_string());
    }
    if read_only {
      args.push("-read-only".to_string());
    }

    Self {
      requested: requested.clone(),
      effective,
      read_only,
      wipe_data,
      downgraded_because,
      args,
    }
  }

  /// The arguments to append to the emulator command line.
  pub fn args(&self) -> &[String] {
    &self.args
  }
}

/// Whether a device may use snapshots at all.
///
/// This exists as a type because the constraint is absolute and easy to forget:
/// `emulator -help-all` documents `-read-only` as "allow running multiple
/// instances of emulators on the same AVD, **but cannot save snapshot**", and
/// the console answers every `avd snapshot save|load|del` with
/// `KO: ... is disabled because "-read-only" was specified`. A read-only
/// fan-out clone must not be offered snapshot controls at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotAvailability {
  pub available: bool,
  pub blocked_by: Option<Downgrade>,
}

impl SnapshotAvailability {
  pub fn for_device(read_only: bool) -> Self {
    if read_only {
      Self {
        available: false,
        blocked_by: Some(Downgrade::ReadOnlyClone),
      }
    } else {
      Self {
        available: true,
        blocked_by: None,
      }
    }
  }
}

/// Reject a snapshot name that cannot be used safely.
///
/// A console snapshot name becomes a directory name under the AVD's
/// `snapshots/`, so a separator or a `..` escapes that directory, and the
/// console protocol is line-based, so a newline is command injection. These are
/// the same rules `console::verb` enforces; they are repeated here because this
/// module also puts a name on an `emulator` command line and into an archive
/// entry, neither of which goes through a verb.
pub fn validate_snapshot_name(name: &str) -> Result<(), String> {
  if name.is_empty() {
    return Err("A snapshot name cannot be empty.".to_string());
  }
  if name.chars().count() > 128 {
    return Err("A snapshot name cannot be longer than 128 characters.".to_string());
  }
  if name.chars().any(|c| c.is_control()) {
    return Err("A snapshot name cannot contain control characters.".to_string());
  }
  if name.contains('/') || name.contains('\\') {
    return Err("A snapshot name cannot contain a path separator.".to_string());
  }
  if name == "." || name == ".." || name.contains("..") {
    return Err("A snapshot name cannot contain \"..\".".to_string());
  }
  if name.starts_with('-') {
    // Otherwise `-snapshot <name>` hands the emulator's own option parser a
    // second flag.
    return Err("A snapshot name cannot start with a dash.".to_string());
  }
  if name.trim() != name {
    return Err("A snapshot name cannot start or end with a space.".to_string());
  }
  Ok(())
}

// ---------------------------------------------------------------------------
// -check-snapshot-loadable
// ---------------------------------------------------------------------------

/// The verdict of `emulator -check-snapshot-loadable`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "camelCase")]
pub enum Loadable {
  /// The emulator said `Loadable`.
  Yes,
  /// The emulator said `Not loadable`, and this is the `Reason:` it gave.
  #[serde(rename_all = "camelCase")]
  No { reason: String },
  /// The emulator never reached a verdict. **This is not "no".** The most
  /// common cause is another instance of the same AVD already running, which
  /// exits non-zero without ever inspecting the snapshot.
  #[serde(rename_all = "camelCase")]
  Unknown { reason: String },
}

/// Split an emulator log line into its level and its message.
///
/// The emulator prefixes its own diagnostics with a padded level and a pipe
/// (`ERROR        | Another emulator instance is running.`) but prints the
/// answers this command exists for with no prefix at all. Returns `None` for
/// the level when there is no prefix.
///
/// Only an all-uppercase run of letters counts as a prefix, so a message that
/// merely contains a pipe is left alone.
pub fn split_log_line(line: &str) -> (Option<&str>, &str) {
  let Some((head, tail)) = line.split_once('|') else {
    return (None, line.trim());
  };
  let level = head.trim();
  if !level.is_empty() && level.chars().all(|c| c.is_ascii_uppercase()) {
    (Some(level), tail.trim())
  } else {
    (None, line.trim())
  }
}

/// Read the verdict out of `emulator -check-snapshot-loadable`'s output.
///
/// # Why the exit code is not the answer
///
/// Captured on this machine, emulator 36.2.12.0:
///
/// ```text
/// $ emulator -avd hoooh -check-snapshot-loadable default_boot   # exit 0
/// snapshot name default_boot
/// Loadable
///
/// $ emulator -avd old -check-snapshot-loadable definitely_not_here   # exit 0
/// snapshot name definitely_not_here
/// Not loadable
/// Reason: Snapshot not found with name: definitely_not_here
///
/// $ emulator -avd Pixel_9a -check-snapshot-loadable default_boot   # exit 1
/// ERROR | Another emulator instance is running. Please close it or run all
/// emulators with -read-only flag.
/// ```
///
/// A healthy snapshot and a missing one **both exit 0**; the one case that
/// exits non-zero is the one where the emulator never looked. Branching on the
/// status therefore inverts the answer: it reports a perfectly good snapshot as
/// broken whenever the device happens to be running, and that is exactly when a
/// user is most likely to ask. The verdict is in the text, and "could not
/// check" is a third outcome, not a synonym for "not loadable".
pub fn parse_check_loadable(exit_code: Option<i32>, text: &str) -> Loadable {
  let mut said_loadable = false;
  let mut said_not_loadable = false;
  let mut reason: Option<String> = None;
  let mut blocker: Option<String> = None;

  for raw in text.lines() {
    let (level, message) = split_log_line(raw);
    match level {
      // The emulator narrates its whole startup at INFO and warns about
      // unrelated features; neither is evidence about the snapshot.
      Some("INFO") | Some("WARNING") | Some("DEBUG") | Some("VERBOSE") => continue,
      Some(_) => {
        // ERROR / FATAL / PANIC: keep the first, which is the cause.
        if blocker.is_none() && !message.is_empty() {
          blocker = Some(message.to_string());
        }
        continue;
      }
      None => {}
    }
    if message.eq_ignore_ascii_case("loadable") {
      said_loadable = true;
    } else if message.eq_ignore_ascii_case("not loadable") {
      said_not_loadable = true;
    } else if let Some(rest) = message.strip_prefix("Reason:") {
      let rest = rest.trim();
      if !rest.is_empty() {
        reason = Some(rest.to_string());
      }
    }
  }

  // "Not loadable" is checked first: it is a complete verdict, and a build
  // that printed both would be telling us the negative one.
  if said_not_loadable {
    let reason = match reason {
      // The literal answer for an archive the emulator cannot interpret. On
      // its own it tells a user nothing they can act on.
      Some(r) if r.trim_end_matches('.').eq_ignore_ascii_case("unknown") => {
        "The emulator rejected the snapshot without saying why. It was most \
         likely taken on a different system image or a different emulator \
         version."
          .to_string()
      }
      Some(r) => r,
      None => "The emulator did not say why.".to_string(),
    };
    return Loadable::No { reason };
  }
  if said_loadable {
    return Loadable::Yes;
  }
  Loadable::Unknown {
    reason: blocker.unwrap_or_else(|| match exit_code {
      Some(code) => format!("The emulator exited with status {code} without reaching a verdict."),
      None => "The emulator was killed before it reached a verdict.".to_string(),
    }),
  }
}

// ---------------------------------------------------------------------------
// config.ini mirror
// ---------------------------------------------------------------------------

/// The one boot key the emulator itself reads.
///
/// Verified by extracting the string tables of both
/// `<sdk>/emulator/emulator` and
/// `<sdk>/emulator/qemu/darwin-aarch64/qemu-system-aarch64`: `fastboot.
/// forceColdBoot` is present in both. The three sibling keys that appear
/// beside it in a real `config.ini` written by the AVD tooling —
/// `fastboot.forceFastBoot`, `fastboot.forceChosenSnapshotBoot` and
/// `fastboot.chosenSnapshotFile` — are **not** in either binary, so they are
/// read somewhere else (Android Studio's own layer) and this module does not
/// write them. Writing keys whose reader has not been identified would be
/// inventing behaviour.
pub const FORCE_COLD_BOOT_KEY: &str = "fastboot.forceColdBoot";

/// Read `fastboot.forceColdBoot`. `None` when the key is absent or is not one
/// of the two values the AVD tooling writes.
pub fn read_force_cold_boot(ini: &IniFile) -> Option<bool> {
  match ini
    .get(FORCE_COLD_BOOT_KEY)?
    .trim()
    .to_ascii_lowercase()
    .as_str()
  {
    "yes" | "true" | "1" => Some(true),
    "no" | "false" | "0" => Some(false),
    _ => None,
  }
}

/// Mirror a boot policy into `config.ini`.
///
/// This is a *mirror*, never the authority. The launch flags in
/// [`LaunchPlan::args`] decide what EmuFleet's own starts do; this key exists
/// so that the same AVD launched from Android Studio, or from a bare
/// `emulator -avd <name>`, does the same thing instead of quietly disagreeing.
///
/// It must be kept in sync in *both* directions. Leaving a stale
/// `forceColdBoot=yes` behind after a user switches to Quick Boot would force a
/// cold boot that no flag asked for, which is the exact class of invisible
/// disagreement this mirror exists to prevent.
pub fn apply_policy_to_ini(ini: &mut IniFile, policy: &BootPolicy) -> Result<(), String> {
  let cold = matches!(policy, BootPolicy::ColdBoot);
  ini.set(FORCE_COLD_BOOT_KEY, if cold { "yes" } else { "no" })
}

// ---------------------------------------------------------------------------
// wipe planning
// ---------------------------------------------------------------------------

/// The boot policy a device keeps after a wipe that removed its snapshots.
/// Pure.
///
/// A named snapshot is gone, so a policy that names one would fail the next
/// start; it becomes Quick Boot, the default for a device. Cold Boot and
/// Quick Boot stay: the wipe itself already forces one cold boot.
pub fn policy_after_wipe(current: &BootPolicy) -> BootPolicy {
  match current {
    BootPolicy::NamedSnapshot { .. } => BootPolicy::QuickBoot,
    other => other.clone(),
  }
}

/// What a factory reset will do, decided before anything is touched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WipePlan {
  /// Snapshot directories to remove before the wipe launch.
  pub delete: Vec<String>,
  /// Snapshots deliberately left alone. They describe the pre-reset `/data`
  /// and the UI should say so.
  pub kept: Vec<String>,
  /// The policy the device must fall back to, because every snapshot it could
  /// have booted from is either gone or older than the reset.
  pub reset_policy_to: BootPolicy,
}

/// Decide which snapshots a factory reset has to remove.
///
/// The Quick Boot snapshot is **not** optional to delete. `-wipe-data` resets
/// `/data`, but Quick Boot restores a whole RAM image captured *before* the
/// reset; leave `default_boot` in place and the very next Quick Boot start
/// silently restores the state the user just erased, so the reset appears to
/// have been undone by itself. Named checkpoints are the user's own data and
/// are kept unless they ask, but they still predate the reset, so the caller is
/// told which ones survived.
pub fn plan_wipe(existing: &[String], delete_named: bool) -> WipePlan {
  let mut delete = Vec::new();
  let mut kept = Vec::new();
  for name in existing {
    if delete_named || name == super::QUICKBOOT_SNAPSHOT {
      delete.push(name.clone());
    } else {
      kept.push(name.clone());
    }
  }
  WipePlan {
    delete,
    kept,
    // A wipe always ends in a cold boot, and any policy pointing at a snapshot
    // now points at something that either no longer exists or no longer
    // matches `/data`.
    reset_policy_to: BootPolicy::ColdBoot,
  }
}

#[cfg(test)]
mod tests {
  use super::{
    BootPolicy, Downgrade, FORCE_COLD_BOOT_KEY, LaunchPlan, Loadable, SnapshotAvailability,
    apply_policy_to_ini, parse_check_loadable, plan_wipe, read_force_cold_boot, split_log_line,
    validate_snapshot_name,
  };
  use crate::avd::ini::IniFile;

  fn args_of(policy: BootPolicy, read_only: bool, wipe: bool) -> Vec<String> {
    LaunchPlan::new(&policy, read_only, wipe).args().to_vec()
  }

  // -- launch arguments -----------------------------------------------------

  #[test]
  fn cold_boot_reproduces_the_flags_emulator_rs_used_to_hard_code() {
    // The whole migration rests on this: the default policy must produce
    // exactly the old behaviour, so defaulting the new field into an existing
    // devices.json changes nothing.
    assert_eq!(
      args_of(BootPolicy::ColdBoot, false, false),
      vec!["-no-snapshot-load", "-no-snapshot-save"]
    );
    assert_eq!(
      LaunchPlan::default().args(),
      ["-no-snapshot-load", "-no-snapshot-save"]
    );
  }

  #[test]
  fn quick_boot_passes_no_snapshot_flags_at_all() {
    // Quick Boot is the emulator's own default; the fix is the *absence* of
    // the two flags, not a new one.
    assert!(args_of(BootPolicy::QuickBoot, false, false).is_empty());
  }

  #[test]
  fn a_named_snapshot_is_loaded_forcibly_and_never_written_back_to() {
    let args = args_of(
      BootPolicy::NamedSnapshot {
        name: "signed-in".to_string(),
      },
      false,
      false,
    );
    assert_eq!(
      args,
      vec![
        "-snapshot",
        "signed-in",
        "-no-snapshot-save",
        "-force-snapshot-load"
      ]
    );
  }

  #[test]
  fn a_named_snapshot_without_force_load_would_silently_cold_boot() {
    // Documenting the reason in an assertion so it cannot be "simplified"
    // away: -help-snapshot says a missing snapshot falls back to a full boot.
    let args = args_of(
      BootPolicy::NamedSnapshot {
        name: "x".to_string(),
      },
      false,
      false,
    );
    assert!(args.iter().any(|a| a == "-force-snapshot-load"));
  }

  #[test]
  fn read_only_forces_a_cold_boot_and_says_why() {
    let plan = LaunchPlan::new(&BootPolicy::QuickBoot, true, false);
    assert_eq!(plan.effective, BootPolicy::ColdBoot);
    assert_eq!(plan.downgraded_because, Some(Downgrade::ReadOnlyClone));
    assert!(plan.args().contains(&"-read-only".to_string()));
    // And never a snapshot flag, which the emulator would refuse.
    assert!(!plan.args().iter().any(|a| a == "-snapshot"));
  }

  #[test]
  fn a_read_only_cold_boot_is_not_reported_as_a_downgrade() {
    // Nothing was taken away, so the UI must not show a warning.
    let plan = LaunchPlan::new(&BootPolicy::ColdBoot, true, false);
    assert_eq!(plan.downgraded_because, None);
    assert!(plan.args().contains(&"-read-only".to_string()));
  }

  #[test]
  fn a_pending_wipe_forces_a_cold_boot_so_the_reset_is_not_undone() {
    let plan = LaunchPlan::new(
      &BootPolicy::NamedSnapshot {
        name: "signed-in".to_string(),
      },
      false,
      true,
    );
    assert_eq!(plan.effective, BootPolicy::ColdBoot);
    assert_eq!(plan.downgraded_because, Some(Downgrade::PendingWipe));
    assert!(plan.args().contains(&"-wipe-data".to_string()));
    assert!(plan.args().contains(&"-no-snapshot-load".to_string()));
  }

  #[test]
  fn an_unusable_snapshot_name_degrades_to_a_cold_boot_instead_of_reaching_argv() {
    // Fail safe: a device must always be startable, and a name that could
    // become a second flag must never be spliced onto the command line.
    let plan = LaunchPlan::new(
      &BootPolicy::NamedSnapshot {
        name: "-wipe-data".to_string(),
      },
      false,
      false,
    );
    assert_eq!(plan.effective, BootPolicy::ColdBoot);
    assert_eq!(
      plan.downgraded_because,
      Some(Downgrade::InvalidSnapshotName)
    );
    assert_eq!(plan.args(), ["-no-snapshot-load", "-no-snapshot-save"]);
  }

  #[test]
  fn the_plan_keeps_what_was_asked_for_alongside_what_it_did() {
    let requested = BootPolicy::QuickBoot;
    let plan = LaunchPlan::new(&requested, true, false);
    assert_eq!(plan.requested, requested);
    assert_eq!(plan.effective, BootPolicy::ColdBoot);
  }

  #[test]
  fn a_plan_serialises_as_a_discriminated_union() {
    let json = serde_json::to_string(&LaunchPlan::new(
      &BootPolicy::NamedSnapshot {
        name: "a".to_string(),
      },
      false,
      false,
    ))
    .expect("serialize");
    assert!(json.contains("\"mode\":\"namedSnapshot\""), "{json}");
    assert!(json.contains("\"name\":\"a\""), "{json}");
  }

  #[test]
  fn a_boot_policy_round_trips_through_json() {
    for policy in [
      BootPolicy::ColdBoot,
      BootPolicy::QuickBoot,
      BootPolicy::NamedSnapshot {
        name: "clean".to_string(),
      },
    ] {
      let json = serde_json::to_string(&policy).expect("serialize");
      let back: BootPolicy = serde_json::from_str(&json).expect("deserialize");
      assert_eq!(back, policy);
    }
  }

  #[test]
  fn the_default_policy_is_cold_boot() {
    assert_eq!(BootPolicy::default(), BootPolicy::ColdBoot);
    assert_eq!(
      serde_json::from_str::<BootPolicy>("{\"mode\":\"coldBoot\"}").expect("parse"),
      BootPolicy::ColdBoot
    );
  }

  #[test]
  fn a_policy_reports_the_snapshot_it_boots_from() {
    assert_eq!(BootPolicy::ColdBoot.snapshot_name(), None);
    assert_eq!(BootPolicy::QuickBoot.snapshot_name(), None);
    assert_eq!(
      BootPolicy::NamedSnapshot {
        name: "n".to_string()
      }
      .snapshot_name(),
      Some("n")
    );
  }

  // -- availability ---------------------------------------------------------

  #[test]
  fn a_read_only_clone_is_offered_no_snapshot_controls() {
    let blocked = SnapshotAvailability::for_device(true);
    assert!(!blocked.available);
    assert_eq!(blocked.blocked_by, Some(Downgrade::ReadOnlyClone));
    assert!(SnapshotAvailability::for_device(false).available);
  }

  // -- names ----------------------------------------------------------------

  #[test]
  fn a_snapshot_name_may_not_escape_its_directory_or_the_command_line() {
    assert!(validate_snapshot_name("clean-login").is_ok());
    assert!(validate_snapshot_name("default_boot").is_ok());
    assert!(validate_snapshot_name("with space").is_ok());
    for bad in [
      "",
      "..",
      ".",
      "a/b",
      "a\\b",
      "../escape",
      "-read-only",
      " leading",
      "trailing ",
      "line\nbreak",
      "nul\0byte",
    ] {
      assert!(
        validate_snapshot_name(bad).is_err(),
        "should have refused {bad:?}"
      );
    }
  }

  #[test]
  fn a_very_long_snapshot_name_is_refused() {
    assert!(validate_snapshot_name(&"a".repeat(129)).is_err());
    assert!(validate_snapshot_name(&"a".repeat(128)).is_ok());
  }

  // -- log lines ------------------------------------------------------------

  #[test]
  fn a_log_prefix_is_split_off_but_an_ordinary_pipe_is_not() {
    assert_eq!(
      split_log_line("ERROR        | Another emulator instance is running."),
      (Some("ERROR"), "Another emulator instance is running.")
    );
    assert_eq!(split_log_line("Loadable"), (None, "Loadable"));
    assert_eq!(
      split_log_line("Reason: a | b"),
      (None, "Reason: a | b"),
      "a message that merely contains a pipe must not be treated as prefixed"
    );
  }

  // -- check-snapshot-loadable ----------------------------------------------

  /// Verbatim from `emulator -avd hoooh -check-snapshot-loadable default_boot`
  /// on this machine (INFO/WARNING lines trimmed for length).
  const LOADABLE: &str = "INFO         | Android emulator version 36.2.12.0 (build_id 14214601) (CL:N/A)\nlibrary_mode host gpu mode host\nsnapshot name default_boot\nLoadable\n";

  /// Verbatim from
  /// `emulator -avd old -check-snapshot-loadable definitely_not_here`.
  const NOT_LOADABLE: &str = "library_mode host gpu mode host\nsnapshot name definitely_not_here\nNot loadable\nReason: Snapshot not found with name: definitely_not_here\n";

  /// Verbatim from a run against an AVD that was already running.
  const BLOCKED: &str = "INFO         |   Checking: hasSufficientSystem\nWARNING      | Another emulator is still running, wait for a sec...\nERROR        | Another emulator instance is running. Please close it or run all emulators with -read-only flag.\n";

  #[test]
  fn a_healthy_snapshot_reads_as_loadable() {
    assert_eq!(parse_check_loadable(Some(0), LOADABLE), Loadable::Yes);
  }

  #[test]
  fn a_missing_snapshot_reads_as_not_loadable_and_keeps_the_emulators_reason() {
    let verdict = parse_check_loadable(Some(0), NOT_LOADABLE);
    let Loadable::No { reason } = verdict else {
      panic!("expected No, got {verdict:?}");
    };
    assert_eq!(reason, "Snapshot not found with name: definitely_not_here");
  }

  /// The bug this parser exists to prevent. Both good and bad snapshots exit
  /// 0; the *blocked* case is the one that exits 1. Reading the status would
  /// call a perfectly healthy snapshot broken whenever the device is running.
  #[test]
  fn a_blocked_check_is_unknown_not_a_negative_verdict() {
    let verdict = parse_check_loadable(Some(1), BLOCKED);
    let Loadable::Unknown { reason } = verdict else {
      panic!("expected Unknown, got {verdict:?}");
    };
    assert!(
      reason.contains("Another emulator instance is running"),
      "{reason}"
    );
  }

  #[test]
  fn a_zero_exit_is_not_enough_to_call_a_snapshot_loadable() {
    // Nothing in the text is a verdict, so the answer is "we do not know".
    assert!(matches!(
      parse_check_loadable(Some(0), "INFO         | starting\n"),
      Loadable::Unknown { .. }
    ));
  }

  #[test]
  fn a_bare_unknown_reason_is_replaced_with_something_actionable() {
    // The literal answer for a tar the emulator cannot interpret.
    let verdict = parse_check_loadable(Some(0), "Not loadable\nReason: Unknown.\n");
    let Loadable::No { reason } = verdict else {
      panic!("expected No");
    };
    assert!(reason.contains("different system image"), "{reason}");
    assert!(!reason.eq_ignore_ascii_case("unknown."));
  }

  #[test]
  fn a_killed_check_reports_that_rather_than_a_status() {
    let verdict = parse_check_loadable(None, "");
    let Loadable::Unknown { reason } = verdict else {
      panic!("expected Unknown");
    };
    assert!(reason.contains("killed"), "{reason}");
  }

  #[test]
  fn a_verdict_serialises_with_a_tag_the_frontend_can_branch_on() {
    let json = serde_json::to_string(&Loadable::No {
      reason: "r".to_string(),
    })
    .expect("serialize");
    assert!(json.contains("\"verdict\":\"no\""), "{json}");
  }

  // -- config.ini mirror ----------------------------------------------------

  /// The four `fastboot.*` lines exactly as they appear in a real
  /// `~/.android/avd/Pixel_9a.avd/config.ini` on this machine.
  const REAL_CONFIG: &str = "AvdId=Pixel_9a\nfastboot.chosenSnapshotFile=\nfastboot.forceChosenSnapshotBoot=no\nfastboot.forceColdBoot=no\nfastboot.forceFastBoot=yes\nhw.ramSize=2048\n";

  #[test]
  fn force_cold_boot_is_read_from_a_real_config_ini() {
    let ini = IniFile::parse(REAL_CONFIG);
    assert_eq!(read_force_cold_boot(&ini), Some(false));
  }

  #[test]
  fn a_missing_or_unparsable_force_cold_boot_reads_as_unknown() {
    assert_eq!(
      read_force_cold_boot(&IniFile::parse("hw.ramSize=2048\n")),
      None
    );
    assert_eq!(
      read_force_cold_boot(&IniFile::parse("fastboot.forceColdBoot=maybe\n")),
      None
    );
  }

  #[test]
  fn the_mirror_is_kept_in_sync_in_both_directions() {
    // A stale forceColdBoot=yes left behind after switching to Quick Boot
    // would force a cold boot no flag asked for.
    let mut ini = IniFile::parse(REAL_CONFIG);
    apply_policy_to_ini(&mut ini, &BootPolicy::ColdBoot).expect("set");
    assert_eq!(read_force_cold_boot(&ini), Some(true));
    apply_policy_to_ini(&mut ini, &BootPolicy::QuickBoot).expect("set");
    assert_eq!(read_force_cold_boot(&ini), Some(false));
    apply_policy_to_ini(
      &mut ini,
      &BootPolicy::NamedSnapshot {
        name: "n".to_string(),
      },
    )
    .expect("set");
    assert_eq!(read_force_cold_boot(&ini), Some(false));
  }

  #[test]
  fn mirroring_the_policy_preserves_every_other_line_of_config_ini() {
    let mut ini = IniFile::parse(REAL_CONFIG);
    apply_policy_to_ini(&mut ini, &BootPolicy::ColdBoot).expect("set");
    let body = ini.to_string_lossless();
    // The file is shared with Android Studio; an edit must not drop keys.
    assert!(body.contains("AvdId=Pixel_9a"), "{body}");
    assert!(body.contains("hw.ramSize=2048"), "{body}");
    assert!(body.contains("fastboot.forceFastBoot=yes"), "{body}");
    assert!(
      body.contains(&format!("{FORCE_COLD_BOOT_KEY}=yes")),
      "{body}"
    );
    // And the keys this module does not own are untouched.
    assert!(
      body.contains("fastboot.forceChosenSnapshotBoot=no"),
      "{body}"
    );
  }

  // -- wipe planning --------------------------------------------------------

  #[test]
  fn a_wipe_always_removes_the_quick_boot_snapshot() {
    // Otherwise the next Quick Boot restores a RAM image captured before the
    // reset and the factory reset appears to undo itself.
    let plan = plan_wipe(
      &[
        "default_boot".to_string(),
        "signed-in".to_string(),
        "clean".to_string(),
      ],
      false,
    );
    assert_eq!(plan.delete, vec!["default_boot"]);
    assert_eq!(plan.kept, vec!["signed-in", "clean"]);
    assert_eq!(plan.reset_policy_to, BootPolicy::ColdBoot);
  }

  #[test]
  fn a_wipe_can_be_asked_to_remove_named_checkpoints_too() {
    let plan = plan_wipe(&["default_boot".to_string(), "signed-in".to_string()], true);
    assert_eq!(plan.delete, vec!["default_boot", "signed-in"]);
    assert!(plan.kept.is_empty());
  }

  #[test]
  fn a_wipe_with_no_snapshots_deletes_nothing() {
    let plan = plan_wipe(&[], false);
    assert!(plan.delete.is_empty());
    assert!(plan.kept.is_empty());
  }

  // -- the wire contract ----------------------------------------------------

  /// `src/types/snapshot.ts` mirrors these names by hand, so a rename here must
  /// fail a test rather than surface as an undefined field in the UI.
  #[test]
  fn the_launch_plan_wire_shape_is_the_one_the_frontend_types_mirror() {
    let plan = LaunchPlan::new(&BootPolicy::QuickBoot, true, false);
    let json = serde_json::to_value(&plan).expect("serialize");
    let object = json.as_object().expect("an object");
    let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
      keys,
      [
        "args",
        "downgradedBecause",
        "effective",
        "readOnly",
        "requested",
        "wipeData",
      ]
    );
    // The UI shows the exact flags a start will use, so `args` is on the wire
    // even though the field is private on this side. A read-only clone was
    // downgraded to a cold boot, so it carries that pair as well as the flag
    // that forced the downgrade.
    assert_eq!(
      object["args"],
      serde_json::json!(["-no-snapshot-load", "-no-snapshot-save", "-read-only"])
    );
    assert_eq!(
      object["downgradedBecause"],
      serde_json::json!("readOnlyClone")
    );
    assert_eq!(
      object["effective"],
      serde_json::json!({ "mode": "coldBoot" })
    );
  }

  #[test]
  fn availability_and_verdicts_serialise_the_way_the_frontend_reads_them() {
    assert_eq!(
      serde_json::to_value(SnapshotAvailability::for_device(true)).expect("serialize"),
      serde_json::json!({ "available": false, "blockedBy": "readOnlyClone" })
    );
    assert_eq!(
      serde_json::to_value(SnapshotAvailability::for_device(false)).expect("serialize"),
      serde_json::json!({ "available": true, "blockedBy": null })
    );
    assert_eq!(
      serde_json::to_value(Loadable::Yes).expect("serialize"),
      serde_json::json!({ "verdict": "yes" })
    );
    assert_eq!(
      serde_json::to_value(Loadable::Unknown {
        reason: "busy".to_string()
      })
      .expect("serialize"),
      serde_json::json!({ "verdict": "unknown", "reason": "busy" })
    );
  }

  #[test]
  fn a_wipe_drops_a_named_snapshot_policy_and_keeps_the_others() {
    use super::policy_after_wipe;
    assert_eq!(
      policy_after_wipe(&BootPolicy::NamedSnapshot {
        name: "signed-in".to_string()
      }),
      BootPolicy::QuickBoot
    );
    assert_eq!(
      policy_after_wipe(&BootPolicy::ColdBoot),
      BootPolicy::ColdBoot
    );
    assert_eq!(
      policy_after_wipe(&BootPolicy::QuickBoot),
      BootPolicy::QuickBoot
    );
  }
}
