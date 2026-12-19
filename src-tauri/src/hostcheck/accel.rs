//! CPU-acceleration preflight.
//!
//! An unaccelerated host does not fail loudly. It boots an emulator that takes
//! minutes instead of seconds, which reads to the user as a hung boot. The app
//! used to decide this with a bare `Path::new("/dev/kvm").exists()` on Linux
//! and nothing at all on macOS or Windows, so there was no verdict to show.
//! Everything here produces a reason string, never a bare bool.
//!
//! The primary source of truth is the SDK's own `emulator-check` binary. Its
//! usage text, quoted from `emulator-check -h` (Pkg.Revision 36.2.12):
//!
//! ```text
//! Usage: emulator-check <argument1> [<argument2>...]
//!
//! Performs the set of checks requested in <argumentX> and returns the result in
//! the following format:
//! <argument1>:
//! <return code for <argument1>>
//! <a single line of text information returned for <argument1>>
//! <argument1>
//! ...
//!
//!     accel       Check the CPU acceleration support
//!     hyper-v     Check if hyper-v is installed and running (Windows)
//!     cpu-info    Return the CPU model information
//!     window-mgr  Return the current window manager name
//!     desktop-env Return the current desktop environment name
//! ```
//!
//! Real output observed on this machine (Apple Silicon, macOS 26.6):
//!
//! ```text
//! accel:
//! 0
//! Hypervisor.Framework OS X Version 26.6
//! accel
//! ```
//!
//! Two traps that the parsing below exists to survive:
//!
//! 1. The per-argument return code is **not** the process exit status. Asking
//!    for `cpu-info` printed a per-argument code of `384` while the process
//!    exited `128`; `accel` printed `0` inside a run that exited non-zero.
//!    Only the per-argument code means anything.
//! 2. `hyper-v` returns code `0` on macOS with the text
//!    `Hyper-V runs only on Windows`. A zero code from `hyper-v` is therefore
//!    NOT evidence of a hypervisor, and it is only consulted on Windows.
//!
//! An unknown argument is reported in-band rather than by failing:
//!
//! ```text
//! vulkan:
//! 100
//! Unknown argument
//! vulkan
//! ```

use crate::runtime::proc::{self, hidden_command};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Per-argument return code `emulator-check` prints for an argument it does
/// not implement. Observed directly: `emulator-check vulkan` -> `100`.
pub const UNKNOWN_ARGUMENT_CODE: i32 = 100;

/// One `<argument>:\n<code>\n<message>\n<argument>` block of `emulator-check`
/// output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckOutcome {
  pub argument: String,
  pub code: i32,
  pub message: String,
}

impl CheckOutcome {
  /// True when `emulator-check` did not recognise the argument at all, which
  /// is how a subcommand missing on this platform/revision presents itself.
  pub fn is_unknown_argument(&self) -> bool {
    self.code == UNKNOWN_ARGUMENT_CODE
  }
}

/// Argument names are plain lowercase tokens (`accel`, `hyper-v`, `cpu-info`).
/// Used to tell a real block header apart from a stray line of prose that
/// happens to end in a colon.
fn is_argument_token(token: &str) -> bool {
  !token.is_empty()
    && token
      .chars()
      .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Parse the whole of `emulator-check`'s stdout into one outcome per argument.
///
/// Deliberately tolerant: a block with no trailing terminator line stops at the
/// start of the next block instead of swallowing the rest of the output, and
/// anything that is not a well-formed block is skipped rather than aborting the
/// parse.
pub fn parse_emulator_check(stdout: &str) -> Vec<CheckOutcome> {
  let lines: Vec<&str> = stdout.lines().map(str::trim).collect();
  let mut out = Vec::new();
  let mut i = 0usize;

  // A block header is `<token>:` immediately followed by a parsable integer.
  let starts_block = |lines: &[&str], at: usize| -> bool {
    lines
      .get(at)
      .and_then(|l| l.strip_suffix(':'))
      .is_some_and(is_argument_token)
      && lines.get(at + 1).is_some_and(|l| l.parse::<i32>().is_ok())
  };

  while i < lines.len() {
    if !starts_block(&lines, i) {
      i += 1;
      continue;
    }
    let argument = lines[i].trim_end_matches(':').to_string();
    let code = lines[i + 1].parse::<i32>().unwrap_or_default();

    let mut j = i + 2;
    let mut message: Vec<&str> = Vec::new();
    while j < lines.len() && lines[j] != argument {
      if starts_block(&lines, j) {
        break;
      }
      message.push(lines[j]);
      j += 1;
    }
    let terminated = lines.get(j).is_some_and(|l| *l == argument);

    out.push(CheckOutcome {
      argument,
      code,
      message: message.join(" ").trim().to_string(),
    });
    i = if terminated { j + 1 } else { j.max(i + 2) };
  }
  out
}

/// Pick one argument's outcome out of a parsed run.
pub fn find_outcome<'a>(outcomes: &'a [CheckOutcome], argument: &str) -> Option<&'a CheckOutcome> {
  outcomes.iter().find(|o| o.argument == argument)
}

/// Whether the host can hardware-accelerate an x86/x86_64 guest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AccelState {
  /// A hypervisor is present and usable.
  Accelerated,
  /// Positively determined to be unavailable.
  NotAccelerated,
  /// Could not be determined. Never treated as success.
  #[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
  Unknown,
}

/// A structured acceleration verdict. `reason` is written to be shown to a
/// user verbatim: the whole point of this module is that an unaccelerated host
/// stops being invisible.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccelVerdict {
  pub state: AccelState,
  /// Which hypervisor answered, when one did.
  pub hypervisor: Option<String>,
  pub reason: String,
  /// The per-argument return code from `emulator-check accel`, when it ran.
  pub check_code: Option<i32>,
  /// The single information line `emulator-check accel` printed, when it ran.
  pub check_message: Option<String>,
}

impl AccelVerdict {
  #[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
  fn unknown(reason: impl Into<String>) -> Self {
    Self {
      state: AccelState::Unknown,
      hypervisor: None,
      reason: reason.into(),
      check_code: None,
      check_message: None,
    }
  }
}

/// Name the hypervisor a message line refers to, if any. Matching is
/// case-insensitive and ordered most-specific first so that a message naming
/// both a product and a generic term resolves to the product.
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub fn hypervisor_name(message: &str) -> Option<String> {
  let lower = message.to_ascii_lowercase();
  const TABLE: &[(&str, &str)] = &[
    ("hypervisor.framework", "Hypervisor.framework"),
    ("hvf", "Hypervisor.framework"),
    ("windows hypervisor platform", "WHPX"),
    ("whpx", "WHPX"),
    ("aehd", "AEHD"),
    ("haxm", "HAXM"),
    ("kvm", "KVM"),
    ("hyper-v", "Hyper-V"),
  ];
  TABLE
    .iter()
    .find(|(needle, _)| lower.contains(needle))
    .map(|(_, name)| (*name).to_string())
}

/// Turn an `emulator-check accel` block into a verdict.
///
/// `default_hypervisor` names the platform's expected hypervisor, used only
/// when the check succeeded but its message did not name one.
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub fn verdict_from_accel_check(
  outcome: Option<&CheckOutcome>,
  default_hypervisor: &str,
) -> AccelVerdict {
  let Some(outcome) = outcome else {
    return AccelVerdict::unknown(
      "Could not run the SDK's `emulator-check accel`, so host CPU acceleration \
       is unverified. x86/x86_64 emulators may be extremely slow.",
    );
  };

  if outcome.is_unknown_argument() {
    return AccelVerdict {
      state: AccelState::Unknown,
      hypervisor: None,
      reason: format!(
        "This emulator-check build does not implement the `accel` check \
         (returned {UNKNOWN_ARGUMENT_CODE}: {}). Host acceleration is unverified.",
        outcome.message
      ),
      check_code: Some(outcome.code),
      check_message: Some(outcome.message.clone()),
    };
  }

  if outcome.code == 0 {
    let hypervisor =
      hypervisor_name(&outcome.message).unwrap_or_else(|| default_hypervisor.to_string());
    let detail = if outcome.message.is_empty() {
      String::new()
    } else {
      format!(" ({})", outcome.message)
    };
    return AccelVerdict {
      state: AccelState::Accelerated,
      hypervisor: Some(hypervisor.clone()),
      reason: format!("Hardware acceleration is available through {hypervisor}{detail}."),
      check_code: Some(outcome.code),
      check_message: Some(outcome.message.clone()),
    };
  }

  let detail = if outcome.message.is_empty() {
    format!("emulator-check accel returned {}", outcome.code)
  } else {
    outcome.message.clone()
  };
  AccelVerdict {
    state: AccelState::NotAccelerated,
    hypervisor: None,
    reason: format!(
      "Host CPU acceleration is NOT available: {detail}. x86/x86_64 emulators \
       will fall back to interpretation and can take many minutes to boot."
    ),
    check_code: Some(outcome.code),
    check_message: Some(outcome.message.clone()),
  }
}

/// macOS verdict. `Hypervisor.framework` is the only accelerator the emulator
/// uses here (`emulator -help-accel`: "On MacOS, it relies on HVF.").
///
/// Compiled on macOS, where [`detect`] calls it, and under `cfg(test)`
/// everywhere so its unit tests run on every host.
#[cfg(any(target_os = "macos", test))]
pub fn macos_verdict(accel: Option<&CheckOutcome>) -> AccelVerdict {
  verdict_from_accel_check(accel, "Hypervisor.framework")
}

/// Windows verdict. `emulator -help-accel` states: "On Windows, it relies on
/// WHPX or AEHD." The `hyper-v` check is supplementary detail only, and is
/// never allowed to upgrade a negative `accel` result, because its return code
/// is 0 even where Hyper-V cannot exist.
///
/// Compiled on Windows, where [`detect`] calls it, and under `cfg(test)`
/// everywhere so its unit tests run on every host.
#[cfg(any(target_os = "windows", test))]
pub fn windows_verdict(
  accel: Option<&CheckOutcome>,
  hyper_v: Option<&CheckOutcome>,
) -> AccelVerdict {
  let mut verdict = verdict_from_accel_check(accel, "WHPX");
  if let Some(hv) = hyper_v.filter(|hv| !hv.is_unknown_argument() && !hv.message.is_empty()) {
    verdict.reason = format!(
      "{} Hyper-V check: {} (code {}).",
      verdict.reason, hv.message, hv.code
    );
  }
  verdict
}

/// What probing `/dev/kvm` found. Existence alone is not enough: a user who is
/// not in the `kvm` group has the node but cannot open it, and the emulator
/// then refuses to start.
///
/// Compiled on Linux, where [`detect`] uses it, and under `cfg(test)`
/// everywhere so its unit tests run on every host.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KvmProbe {
  /// No `/dev/kvm` node at all.
  Missing,
  /// The node exists but could not be opened for reading.
  PermissionDenied,
  /// The node exists and could not be opened for some other reason.
  OpenFailed(String),
  /// The node exists and opened for reading.
  Readable,
}

/// Linux verdict from a `/dev/kvm` probe. `emulator -help-accel`: "On Linux,
/// it relies on KVM being installed."
#[cfg(any(target_os = "linux", test))]
pub fn kvm_verdict(probe: &KvmProbe) -> AccelVerdict {
  match probe {
    KvmProbe::Readable => AccelVerdict {
      state: AccelState::Accelerated,
      hypervisor: Some("KVM".to_string()),
      reason: "Hardware acceleration is available through KVM (/dev/kvm is present and \
               readable)."
        .to_string(),
      check_code: None,
      check_message: None,
    },
    KvmProbe::Missing => AccelVerdict {
      state: AccelState::NotAccelerated,
      hypervisor: None,
      reason: "Host CPU acceleration is NOT available: /dev/kvm does not exist. Load the \
               kvm modules, or enable virtualisation in firmware. x86/x86_64 emulators \
               will be unusably slow."
        .to_string(),
      check_code: None,
      check_message: None,
    },
    KvmProbe::PermissionDenied => AccelVerdict {
      state: AccelState::NotAccelerated,
      hypervisor: None,
      reason: "Host CPU acceleration is NOT available: /dev/kvm exists but this user \
               cannot open it. Add your user to the `kvm` group and log back in. \
               x86/x86_64 emulators will be unusably slow until then."
        .to_string(),
      check_code: None,
      check_message: None,
    },
    KvmProbe::OpenFailed(err) => AccelVerdict {
      state: AccelState::NotAccelerated,
      hypervisor: None,
      reason: format!(
        "Host CPU acceleration is NOT available: /dev/kvm exists but could not be \
         opened ({err}). x86/x86_64 emulators will be unusably slow."
      ),
      check_code: None,
      check_message: None,
    },
  }
}

/// Path to the bundled `emulator-check`, which lives beside `emulator`.
pub fn emulator_check_path(sdk_root: &Path) -> PathBuf {
  let bin = if cfg!(target_os = "windows") {
    "emulator-check.exe"
  } else {
    "emulator-check"
  };
  sdk_root.join("emulator").join(bin)
}

/// Run `emulator-check` with `arguments` and parse every block it printed.
///
/// The process exit status is ignored on purpose: it is an aggregate that is
/// non-zero for perfectly successful runs (`cpu-info` alone exits 128 here).
/// Only stdout is authoritative.
pub fn run_emulator_check(
  sdk_root: &Path,
  arguments: &[&str],
) -> Result<Vec<CheckOutcome>, String> {
  run_emulator_check_with(sdk_root, arguments, super::PROBE_TIMEOUT)
}

/// [`run_emulator_check`] with the deadline injected, so the timeout itself is
/// testable without waiting ten seconds.
///
/// A deadline is not optional here. This probe reaches a hypervisor query
/// (WHPX/Hyper-V on Windows, `/dev/kvm` on Linux) and is called from
/// `create_device` and from every host-preflight command, so an unbounded
/// `.output()` — which is what this used to be — could freeze the window with
/// no way out. A probe that does not answer in time is treated as a probe that
/// is not available.
pub fn run_emulator_check_with(
  sdk_root: &Path,
  arguments: &[&str],
  timeout: Duration,
) -> Result<Vec<CheckOutcome>, String> {
  let bin = emulator_check_path(sdk_root);
  if !bin.exists() {
    return Err(format!("emulator-check not found at {}", bin.display()));
  }
  let mut command = hidden_command(&bin);
  command.args(arguments);
  let output = proc::run_capturing(command, timeout)
    .map_err(|e| format!("failed to run {}: {e}", bin.display()))?;
  Ok(parse_emulator_check(&output.stdout))
}

/// Probe `/dev/kvm` for existence *and* readability.
#[cfg(target_os = "linux")]
fn probe_kvm() -> KvmProbe {
  use std::fs::OpenOptions;
  use std::io::ErrorKind;

  let path = Path::new("/dev/kvm");
  if !path.exists() {
    return KvmProbe::Missing;
  }
  match OpenOptions::new().read(true).open(path) {
    Ok(_) => KvmProbe::Readable,
    Err(e) if e.kind() == ErrorKind::PermissionDenied => KvmProbe::PermissionDenied,
    Err(e) => KvmProbe::OpenFailed(e.to_string()),
  }
}

/// The acceleration verdict for the running host, using the platform's real
/// source of truth.
pub fn detect(outcomes: &[CheckOutcome]) -> AccelVerdict {
  #[cfg(target_os = "linux")]
  {
    let _ = outcomes;
    kvm_verdict(&probe_kvm())
  }
  #[cfg(target_os = "macos")]
  {
    macos_verdict(find_outcome(outcomes, "accel"))
  }
  #[cfg(target_os = "windows")]
  {
    windows_verdict(
      find_outcome(outcomes, "accel"),
      find_outcome(outcomes, "hyper-v"),
    )
  }
  #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
  {
    let _ = outcomes;
    AccelVerdict::unknown(
      "Host CPU acceleration is unverified: this platform has no supported \
       Android emulator hypervisor.",
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// Verbatim stdout of `emulator-check accel hyper-v cpu-info window-mgr
  /// desktop-env` on the development machine (macOS 26.6, Apple Silicon,
  /// emulator Pkg.Revision 36.2.12).
  const REAL_MACOS_OUTPUT: &str = "\
accel:
0
Hypervisor.Framework OS X Version 26.6
accel
hyper-v:
0
Hyper-V runs only on Windows
hyper-v
cpu-info:
384
Apple CPU|Virtualization is supported||Bare metal|64-bit CPU|
cpu-info
window-mgr:
0
Mac
window-mgr
desktop-env:
0
Mac
desktop-env
";

  #[test]
  fn parses_every_block_of_real_macos_output() {
    let parsed = parse_emulator_check(REAL_MACOS_OUTPUT);
    let names: Vec<&str> = parsed.iter().map(|o| o.argument.as_str()).collect();
    assert_eq!(
      names,
      vec!["accel", "hyper-v", "cpu-info", "window-mgr", "desktop-env"]
    );
  }

  #[test]
  fn parses_accel_code_and_message() {
    let parsed = parse_emulator_check(REAL_MACOS_OUTPUT);
    let accel = find_outcome(&parsed, "accel").expect("accel block");
    assert_eq!(accel.code, 0);
    assert_eq!(accel.message, "Hypervisor.Framework OS X Version 26.6");
  }

  #[test]
  fn per_argument_code_is_not_the_exit_status() {
    // `cpu-info` reports 384 while the process exits 128. The parser must
    // surface the in-band code, not conflate the two.
    let parsed = parse_emulator_check(REAL_MACOS_OUTPUT);
    let cpu = find_outcome(&parsed, "cpu-info").expect("cpu-info block");
    assert_eq!(cpu.code, 384);
    assert!(cpu.message.starts_with("Apple CPU|"));
  }

  #[test]
  fn parses_unknown_argument_block() {
    let parsed = parse_emulator_check("vulkan:\n100\nUnknown argument\nvulkan\n");
    let vulkan = find_outcome(&parsed, "vulkan").expect("vulkan block");
    assert_eq!(vulkan.code, UNKNOWN_ARGUMENT_CODE);
    assert!(vulkan.is_unknown_argument());
  }

  #[test]
  fn ignores_prose_that_ends_in_a_colon() {
    let noise = "Usage: emulator-check <argument1>:\nsomething\naccel:\n0\nHVF\naccel\n";
    let parsed = parse_emulator_check(noise);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].argument, "accel");
  }

  #[test]
  fn missing_terminator_does_not_swallow_the_next_block() {
    let truncated = "accel:\n0\nHVF\nhyper-v:\n0\nHyper-V runs only on Windows\nhyper-v\n";
    let parsed = parse_emulator_check(truncated);
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].message, "HVF");
    assert_eq!(parsed[1].argument, "hyper-v");
  }

  #[test]
  fn empty_output_parses_to_nothing() {
    assert!(parse_emulator_check("").is_empty());
  }

  #[test]
  fn hypervisor_name_recognises_real_messages() {
    assert_eq!(
      hypervisor_name("Hypervisor.Framework OS X Version 26.6").as_deref(),
      Some("Hypervisor.framework")
    );
    assert_eq!(
      hypervisor_name("WHPX (10.0.19041) is installed and usable.").as_deref(),
      Some("WHPX")
    );
    assert_eq!(
      hypervisor_name("KVM (version 12) is installed").as_deref(),
      Some("KVM")
    );
    assert_eq!(hypervisor_name("no accelerator here"), None);
  }

  #[test]
  fn macos_real_output_is_accelerated() {
    let parsed = parse_emulator_check(REAL_MACOS_OUTPUT);
    let verdict = macos_verdict(find_outcome(&parsed, "accel"));
    assert_eq!(verdict.state, AccelState::Accelerated);
    assert_eq!(verdict.hypervisor.as_deref(), Some("Hypervisor.framework"));
    assert_eq!(verdict.check_code, Some(0));
  }

  #[test]
  fn nonzero_accel_code_is_not_accelerated_and_says_why() {
    let outcome = CheckOutcome {
      argument: "accel".to_string(),
      code: 1,
      message: "HAXM is not installed on this machine".to_string(),
    };
    let verdict = verdict_from_accel_check(Some(&outcome), "WHPX");
    assert_eq!(verdict.state, AccelState::NotAccelerated);
    assert!(verdict.reason.contains("HAXM is not installed"));
    assert!(verdict.hypervisor.is_none());
  }

  #[test]
  fn absent_check_is_unknown_never_accelerated() {
    let verdict = verdict_from_accel_check(None, "WHPX");
    assert_eq!(verdict.state, AccelState::Unknown);
    assert_eq!(verdict.check_code, None);
  }

  #[test]
  fn unknown_argument_is_unknown_never_accelerated() {
    let outcome = CheckOutcome {
      argument: "accel".to_string(),
      code: UNKNOWN_ARGUMENT_CODE,
      message: "Unknown argument".to_string(),
    };
    let verdict = verdict_from_accel_check(Some(&outcome), "WHPX");
    assert_eq!(verdict.state, AccelState::Unknown);
  }

  #[test]
  fn zero_from_hyper_v_never_upgrades_a_negative_accel() {
    // The exact trap this machine exhibits: `hyper-v` -> code 0, message
    // "Hyper-V runs only on Windows".
    let accel = CheckOutcome {
      argument: "accel".to_string(),
      code: 1,
      message: "WHPX is not installed".to_string(),
    };
    let hv = CheckOutcome {
      argument: "hyper-v".to_string(),
      code: 0,
      message: "Hyper-V runs only on Windows".to_string(),
    };
    let verdict = windows_verdict(Some(&accel), Some(&hv));
    assert_eq!(verdict.state, AccelState::NotAccelerated);
    assert!(verdict.reason.contains("Hyper-V check:"));
  }

  #[test]
  fn kvm_existence_alone_is_not_enough() {
    assert_eq!(
      kvm_verdict(&KvmProbe::PermissionDenied).state,
      AccelState::NotAccelerated
    );
    assert!(
      kvm_verdict(&KvmProbe::PermissionDenied)
        .reason
        .contains("kvm` group")
    );
    assert_eq!(
      kvm_verdict(&KvmProbe::Missing).state,
      AccelState::NotAccelerated
    );
    assert_eq!(
      kvm_verdict(&KvmProbe::OpenFailed("EBUSY".into())).state,
      AccelState::NotAccelerated
    );
    assert_eq!(
      kvm_verdict(&KvmProbe::Readable).state,
      AccelState::Accelerated
    );
    assert_eq!(
      kvm_verdict(&KvmProbe::Readable).hypervisor.as_deref(),
      Some("KVM")
    );
  }

  /// The probe reaches a hypervisor query and is called from synchronous
  /// commands, so it must give up rather than wait. With no deadline (an
  /// `.output()`, which is what this was) the call blocks for as long as the
  /// binary decides to.
  #[cfg(unix)]
  #[test]
  fn a_wedged_emulator_check_is_abandoned_at_its_deadline() {
    let sdk = tempfile::TempDir::new().expect("tempdir");
    let dir = sdk.path().join("emulator");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let bin = dir.join("emulator-check");
    crate::runtime::proc::test_stub::install(&bin, "#!/bin/sh\nsleep 30\n");

    let started = std::time::Instant::now();
    let error = super::run_emulator_check_with(
      sdk.path(),
      &["accel"],
      std::time::Duration::from_millis(200),
    )
    .expect_err("a probe that never answers is not an answer");

    assert!(error.contains("timed out"), "{error}");
    assert!(
      started.elapsed() < std::time::Duration::from_secs(5),
      "the caller waited {:?}",
      started.elapsed()
    );
  }

  /// A probe that exits non-zero has still answered: `cpu-info` alone exits
  /// 128 on this machine. Only stdout is authoritative.
  #[cfg(unix)]
  #[test]
  fn a_non_zero_exit_still_yields_its_parsed_blocks() {
    let sdk = tempfile::TempDir::new().expect("tempdir");
    let dir = sdk.path().join("emulator");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let bin = dir.join("emulator-check");
    crate::runtime::proc::test_stub::install(
      &bin,
      "#!/bin/sh\necho accel:\necho 0\necho 'Hypervisor.Framework OS X Version 26.6'\necho accel\nexit 128\n",
    );

    let outcomes =
      super::run_emulator_check_with(sdk.path(), &["accel"], std::time::Duration::from_secs(10))
        .expect("parsed");
    assert_eq!(outcomes.len(), 1, "{outcomes:?}");
    assert_eq!(outcomes[0].argument, "accel");
    assert_eq!(outcomes[0].code, 0);
  }

  #[test]
  fn emulator_check_path_sits_beside_the_emulator() {
    let path = emulator_check_path(Path::new("/sdk"));
    assert!(path.ends_with(if cfg!(target_os = "windows") {
      "emulator-check.exe"
    } else {
      "emulator-check"
    }));
    assert!(path.to_string_lossy().contains("emulator"));
  }
}
