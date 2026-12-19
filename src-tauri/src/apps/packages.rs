//! The package manager verbs: describe, uninstall, clear, force-stop, launch,
//! enable and disable.
//!
//! Listing and `dumpsys package` already live in [`crate::adb::install`] and
//! are reused rather than reimplemented. What is here is everything that layer
//! does not have, plus the parsers for it.
//!
//! # The exit code lies, in three different directions
//!
//! Every claim below was captured on this machine against `emulator-5554`
//! (`android-36/google_apis_playstore/arm64-v8a`, platform-tools 36.0.0).
//! Each one is a place where trusting the status would report the wrong thing:
//!
//! ```text
//! # 1. Success on stdout, exit 0 — but the answer is "no".
//! $ adb shell cmd package resolve-activity --brief com.voidhum.fpprobe
//! No activity found
//! exit=0
//!
//! # 2. Nothing at all, exit 0 — for a package that does not exist.
//! $ adb shell am force-stop com.nope.nope
//! exit=0
//!
//! # 3. A fifteen-line Java stack trace, exit 255.
//! $ adb shell pm disable-user com.nope.nope
//!
//! Exception occurred while executing 'disable-user':
//! java.lang.IllegalArgumentException: Unknown package: com.nope.nope
//!     at com.android.server.pm.PackageManagerService.setEnabledSettings(PackageManagerService.java:3946)
//!     ... thirteen more frames ...
//! exit=255
//! ```
//!
//! So: [`parse_resolved_activity`] reads the *text*; [`force_stop`] documents
//! that it cannot confirm anything and checks the package exists first when the
//! caller asks it to; and [`parse_shell_exception`] pulls the one useful line
//! out of the stack trace so the user reads
//! `Unknown package: com.nope.nope` instead of fifteen frames of
//! `PackageManagerService`.
//!
//! The happy paths, also captured:
//!
//! ```text
//! $ adb shell cmd package resolve-activity --brief com.whatsapp
//! priority=0 preferredOrder=0 match=0x108000 specificIndex=-1 isDefault=false
//! com.whatsapp/.Main
//!
//! $ adb shell pm clear com.voidhum.fpprobe        → Success            exit=0
//! $ adb shell pm clear com.nope.nope              → Failed             exit=1
//! $ adb shell pm disable-user com.voidhum.fpprobe → Package com.voidhum.fpprobe new state: disabled-user
//! $ adb shell pm enable com.voidhum.fpprobe       → Package com.voidhum.fpprobe new state: enabled
//!
//! $ adb shell am start -W -n com.android.settings/.Settings
//! Starting: Intent { cmp=com.android.settings/.Settings }
//! Warning: Activity not started, intent has been delivered to currently running top-most instance.
//! Status: ok
//! LaunchState: UNKNOWN (0)
//! Activity: com.android.settings/.homepage.SettingsHomepageActivity
//! TotalTime: 0
//! WaitTime: 7
//! Complete
//!
//! $ adb shell am start -n com.nope.nope/.Main
//! Starting: Intent { cmp=com.nope.nope/.Main }
//! Error type 3
//! Error: Activity class {com.nope.nope/com.nope.nope.Main} does not exist.
//! exit=1
//! ```

use super::AppsError;
use crate::adb::install::validate_package_name;
use crate::adb::serial::Serial;
use crate::adb::shell::{self, Quoting};
use crate::adb::{Adb, SHELL_TIMEOUT};

// ---------------------------------------------------------------------------
// argv construction — pure
// ---------------------------------------------------------------------------

/// Which Android user a verb applies to.
///
/// `pm clear`, `pm enable`, `pm disable-user` and `am force-stop` all take
/// `--user USER_ID`, quoted from `pm help` and `am help` on this device. `None`
/// means "leave the flag off", which lets the shell's own default apply — the
/// current user — rather than this app hard-coding `0` and being wrong on a
/// device with a work profile.
pub type UserId = Option<u32>;

fn push_user(args: &mut Vec<String>, user: UserId) {
  if let Some(user) = user {
    args.push("--user".to_string());
    args.push(user.to_string());
  }
}

/// `pm clear [--user USER_ID] [--cache-only] PACKAGE`, quoted from `pm help`.
pub fn clear_args(package: &str, cache_only: bool, user: UserId) -> Vec<String> {
  let mut args = vec!["pm".to_string(), "clear".to_string()];
  push_user(&mut args, user);
  if cache_only {
    args.push("--cache-only".to_string());
  }
  args.push(package.to_string());
  args
}

/// `am force-stop [--user <USER_ID> | all | current] <PACKAGE>`, quoted from
/// `am help`.
pub fn force_stop_args(package: &str, user: UserId) -> Vec<String> {
  let mut args = vec!["am".to_string(), "force-stop".to_string()];
  push_user(&mut args, user);
  args.push(package.to_string());
  args
}

/// `pm enable` / `pm disable-user`, quoted from `pm help`:
///
/// ```text
///   enable [--user USER_ID] PACKAGE_OR_COMPONENT
///   disable [--user USER_ID] PACKAGE_OR_COMPONENT
///   disable-user [--user USER_ID] PACKAGE_OR_COMPONENT
/// ```
///
/// `disable-user` rather than `disable` is deliberate. Plain `disable` needs a
/// privileged caller and fails from the shell for most packages; `disable-user`
/// is the one `adb shell` can actually use, and it is what "turn this app off"
/// means to a user. The distinction is not cosmetic: choosing `disable` here
/// would make the feature fail on every third-party app.
pub fn set_enabled_args(package: &str, enabled: bool, user: UserId) -> Vec<String> {
  let verb = if enabled { "enable" } else { "disable-user" };
  let mut args = vec!["pm".to_string(), verb.to_string()];
  push_user(&mut args, user);
  args.push(package.to_string());
  args
}

/// `cmd package resolve-activity --brief PACKAGE`.
///
/// `--brief` cuts a forty-line `ActivityInfo` dump down to one component line;
/// both shapes were captured and the brief one is what this parses.
pub fn resolve_activity_args(package: &str, user: UserId) -> Vec<String> {
  let mut args = vec![
    "cmd".to_string(),
    "package".to_string(),
    "resolve-activity".to_string(),
    "--brief".to_string(),
  ];
  push_user(&mut args, user);
  args.push(package.to_string());
  args
}

/// `am start -W -n <component>`.
///
/// `-W` is "wait for launch to complete (initial display)" per `am help`, and
/// it is what turns a fire-and-forget into something with an outcome:
/// `Status: ok`, an `Activity:` line and timings. Without it, `am start`
/// prints only `Starting: Intent {…}` and the caller cannot tell a launch from
/// a no-op.
pub fn launch_args(component: &str, user: UserId) -> Vec<String> {
  let mut args = vec!["am".to_string(), "start".to_string(), "-W".to_string()];
  push_user(&mut args, user);
  args.push("-n".to_string());
  args.push(component.to_string());
  args
}

/// Make a component name absolute, the way `am` expects it.
///
/// `cmd package resolve-activity --brief` answers `com.whatsapp/.Main` — a
/// relative class name with a leading dot, which `am start -n` accepts as is.
/// A caller supplying a bare class name gets the package prefixed.
pub fn normalize_component(package: &str, component: &str) -> String {
  let component = component.trim();
  if component.contains('/') {
    return component.to_string();
  }
  format!("{package}/{component}")
}

/// Reject a component that is not one, before it reaches `am`.
///
/// The component is quoted for the device shell by
/// [`crate::adb::shell::quote_arg`], so this is not about injection. It is
/// about a leading `-` reaching `am`'s option parser, and about whitespace
/// splitting one component into two arguments on the far side.
pub fn validate_component(component: &str) -> Result<(), AppsError> {
  let trimmed = component.trim();
  if trimmed.is_empty() {
    return Err(AppsError::Rejected(
      "No activity was given to launch.".to_string(),
    ));
  }
  if trimmed.starts_with('-') {
    return Err(AppsError::Rejected(format!(
      "{trimmed:?} starts with '-', which am would read as one of its own options."
    )));
  }
  let (package, class) = trimmed.split_once('/').unwrap_or((trimmed, ""));
  validate_package_name(package).map_err(|_| {
    AppsError::Rejected(format!(
      "{package:?} is not a valid Android package name, so {trimmed:?} is not a component."
    ))
  })?;
  if let Some(bad) = class
    .chars()
    .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '$')))
  {
    return Err(AppsError::Rejected(format!(
      "{trimmed:?} is not a component name: the class part contains {bad:?}."
    )));
  }
  Ok(())
}

// ---------------------------------------------------------------------------
// parsers — pure
// ---------------------------------------------------------------------------

/// What `resolve-activity --brief` answered.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "component")]
pub enum ResolvedActivity {
  /// The component to hand `am start -n`.
  Found(String),
  /// `No activity found`. The app is installed but has nothing with a LAUNCHER
  /// intent filter — a library, a service-only app, or a test APK. Captured
  /// live for `com.voidhum.fpprobe`.
  None,
}

/// Parse `cmd package resolve-activity --brief`.
///
/// Real output, both branches, captured on this machine:
///
/// ```text
/// priority=0 preferredOrder=0 match=0x108000 specificIndex=-1 isDefault=false
/// com.whatsapp/.Main
///
/// No activity found
/// ```
///
/// **Both exit 0**, so the text is the only signal. The component is the last
/// line that looks like one; the `priority=…` preamble is skipped by shape
/// rather than by position, because a device that prints no preamble must still
/// parse.
pub fn parse_resolved_activity(text: &str) -> ResolvedActivity {
  for line in text.lines().rev() {
    let line = line.trim();
    if line.is_empty() {
      continue;
    }
    if line.eq_ignore_ascii_case("No activity found") {
      return ResolvedActivity::None;
    }
    // The preamble is a run of `key=value` pairs and has no `/`.
    if line.contains('=') && !line.contains('/') {
      continue;
    }
    if let Some((package, class)) = line.split_once('/')
      && !package.is_empty()
      && !class.is_empty()
      && !package.contains(' ')
      && !class.contains(' ')
    {
      return ResolvedActivity::Found(line.to_string());
    }
  }
  ResolvedActivity::None
}

/// What `am start -W` did.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LaunchOutcome {
  /// True only when `am` reported `Status: ok` (or printed no error at all on a
  /// device whose `am` omits the status line).
  pub started: bool,
  /// The activity that actually came up, which is often not the one asked for:
  /// launching `com.android.settings/.Settings` reported
  /// `com.android.settings/.homepage.SettingsHomepageActivity`.
  pub activity: Option<String>,
  /// `TotalTime:` in milliseconds.
  pub total_time_ms: Option<u64>,
  /// `WaitTime:` in milliseconds.
  pub wait_time_ms: Option<u64>,
  /// `Warning: Activity not started, intent has been delivered to currently
  /// running top-most instance.` — the app was already in front.
  pub warning: Option<String>,
  /// `Error: Activity class {…} does not exist.`
  pub error: Option<String>,
}

/// Parse `am start -W` output.
pub fn parse_launch(text: &str) -> LaunchOutcome {
  let mut outcome = LaunchOutcome::default();
  let mut saw_status = false;
  for raw in text.lines() {
    let line = raw.trim();
    if let Some(value) = line.strip_prefix("Status:") {
      saw_status = true;
      outcome.started = value.trim().eq_ignore_ascii_case("ok");
    } else if let Some(value) = line.strip_prefix("Activity:") {
      outcome.activity = Some(value.trim().to_string()).filter(|v| !v.is_empty());
    } else if let Some(value) = line.strip_prefix("TotalTime:") {
      outcome.total_time_ms = value.trim().parse().ok();
    } else if let Some(value) = line.strip_prefix("WaitTime:") {
      outcome.wait_time_ms = value.trim().parse().ok();
    } else if let Some(value) = line.strip_prefix("Warning:") {
      outcome.warning = Some(value.trim().to_string());
    } else if let Some(value) = line.strip_prefix("Error:") {
      outcome.error = Some(value.trim().to_string());
    }
  }
  // A device whose `am` prints no `Status:` line still says `Starting: Intent`
  // and nothing else on success, so absence of an error is the fallback signal.
  // Captured: `am start -W -n com.nope.nope/.Main` prints `Starting:`,
  // `Error type 3` and `Error: …` with **no** `Status:` line at all, and exits 1.
  if !saw_status {
    outcome.started = outcome.error.is_none() && text.contains("Starting:");
  }
  // An `Error:` line always wins, whatever the status said. Reporting a launch
  // that did not happen is the worse failure, and it costs nothing to refuse it.
  if outcome.error.is_some() {
    outcome.started = false;
  }
  outcome
}

/// The enabled state `pm` reported.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnabledState {
  Enabled,
  /// `disabled-user`: switched off by the user, which is what `pm disable-user`
  /// sets and the only state `adb shell` can reach for a normal app.
  DisabledUser,
  /// `disabled`: switched off by the system.
  Disabled,
  /// Anything else `pm` prints, kept verbatim rather than flattened.
  Other(String),
}

/// Parse `Package com.x new state: disabled-user`, captured verbatim.
pub fn parse_enabled_state(text: &str) -> Option<EnabledState> {
  let state = text
    .lines()
    .filter_map(|line| line.trim().split_once("new state:"))
    .map(|(_, state)| state.trim())
    .next_back()?;
  Some(match state {
    "enabled" => EnabledState::Enabled,
    "disabled-user" => EnabledState::DisabledUser,
    "disabled" => EnabledState::Disabled,
    other => EnabledState::Other(other.to_string()),
  })
}

/// Pull the one useful line out of a `cmd`/`pm` Java stack trace.
///
/// Captured verbatim for `pm disable-user com.nope.nope`, which exits 255 and
/// prints sixteen lines. The user needs the second one:
///
/// ```text
/// Exception occurred while executing 'disable-user':
/// java.lang.IllegalArgumentException: Unknown package: com.nope.nope
///     at com.android.server.pm.PackageManagerService.setEnabledSettings(PackageManagerService.java:3946)
///     ...
/// ```
///
/// Returns `Unknown package: com.nope.nope` — the exception class prefix is
/// dropped too, because `java.lang.IllegalArgumentException` tells a user
/// nothing.
pub fn parse_shell_exception(text: &str) -> Option<String> {
  let mut lines = text.lines().map(str::trim);
  lines.find(|line| line.starts_with("Exception occurred while executing"))?;
  let detail = lines.find(|line| !line.is_empty() && !line.starts_with("at "))?;
  // `java.lang.IllegalArgumentException: Unknown package: com.nope.nope`
  // → `Unknown package: com.nope.nope`
  let trimmed = detail
    .split_once(": ")
    .filter(|(class, _)| class.contains('.') && !class.contains(' '))
    .map(|(_, message)| message)
    .unwrap_or(detail);
  Some(trimmed.to_string())
}

/// Turn whatever a `pm`/`am`/`cmd` invocation printed into one sentence.
///
/// The order matters: a stack trace is the most specific thing available, then
/// the first non-empty line, then the fact that nothing was said at all.
pub fn shell_failure_message(verb: &str, package: &str, combined: &str) -> String {
  if let Some(detail) = parse_shell_exception(combined) {
    return format!("{verb} failed for {package}: {detail}");
  }
  let first = combined
    .lines()
    .map(str::trim)
    .find(|line| !line.is_empty())
    .unwrap_or("");
  if first.is_empty() {
    format!("{verb} failed for {package}, and the device printed nothing.")
  } else {
    format!("{verb} failed for {package}: {first}")
  }
}

// ---------------------------------------------------------------------------
// IO
// ---------------------------------------------------------------------------

/// Run one device-side command and hand back both streams as text plus the
/// remote exit code.
///
/// `adb shell` rather than `exec-out`, because the remote status and the
/// separation of stdout from stderr are exactly what these verbs are judged on.
async fn run_shell(
  adb: &Adb,
  serial: &Serial,
  args: &[String],
) -> Result<(Option<i32>, String), AppsError> {
  let captured = shell::run(adb, serial, args, Quoting::Quoted, SHELL_TIMEOUT).await?;
  Ok((captured.code, captured.combined_text()))
}

/// What one package-manager verb did.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VerbOutcome {
  pub succeeded: bool,
  /// A sentence naming the verb, the package and what the device said.
  pub message: String,
  /// Everything the device printed, kept verbatim.
  pub raw: String,
}

/// `pm clear PACKAGE`.
///
/// Captured: `Success` / exit 0 for a real package, `Failed` / exit 1 for one
/// that does not exist. Both the word and the status are checked, because
/// `Failed` on stdout with a zero exit has been seen from `cmd` shims.
pub async fn clear_data(
  adb: &Adb,
  serial: &Serial,
  package: &str,
  cache_only: bool,
  user: UserId,
) -> Result<VerbOutcome, AppsError> {
  validate_package_name(package)?;
  let args = clear_args(package, cache_only, user);
  let (code, text) = run_shell(adb, serial, &args).await?;
  let succeeded = code == Some(0) && text.lines().any(|line| line.trim() == "Success");
  Ok(VerbOutcome {
    succeeded,
    message: if succeeded {
      if cache_only {
        format!("Cleared {package}'s cache.")
      } else {
        format!("Cleared {package}'s data and cache.")
      }
    } else {
      shell_failure_message("Clearing data", package, &text)
    },
    raw: text,
  })
}

/// `am force-stop PACKAGE`.
///
/// **`am force-stop` cannot fail and cannot confirm.** Captured on this
/// machine: `am force-stop com.nope.nope` for a package that does not exist
/// prints nothing and exits 0, exactly like a successful stop. So when
/// `confirm_installed` is set, the package's presence is checked with
/// `pm path` first — otherwise this command would cheerfully report that it
/// stopped an app the device has never heard of.
pub async fn force_stop(
  adb: &Adb,
  serial: &Serial,
  package: &str,
  user: UserId,
  confirm_installed: bool,
) -> Result<VerbOutcome, AppsError> {
  validate_package_name(package)?;
  if confirm_installed && !is_installed(adb, serial, package, user).await? {
    return Ok(VerbOutcome {
      succeeded: false,
      message: format!("{package} is not installed on this device, so there was nothing to stop."),
      raw: String::new(),
    });
  }
  let args = force_stop_args(package, user);
  let (code, text) = run_shell(adb, serial, &args).await?;
  let succeeded = code == Some(0);
  Ok(VerbOutcome {
    succeeded,
    message: if succeeded {
      format!("Stopped {package}.")
    } else {
      shell_failure_message("Stopping", package, &text)
    },
    raw: text,
  })
}

/// `pm enable` / `pm disable-user`.
pub async fn set_enabled(
  adb: &Adb,
  serial: &Serial,
  package: &str,
  enabled: bool,
  user: UserId,
) -> Result<VerbOutcome, AppsError> {
  validate_package_name(package)?;
  let args = set_enabled_args(package, enabled, user);
  let (code, text) = run_shell(adb, serial, &args).await?;
  let state = parse_enabled_state(&text);
  let succeeded = code == Some(0) && state.is_some();
  Ok(VerbOutcome {
    succeeded,
    message: match (&state, enabled) {
      (Some(_), true) => format!("{package} is enabled."),
      (Some(_), false) => format!("{package} is disabled. Its data is untouched."),
      (None, true) => shell_failure_message("Enabling", package, &text),
      (None, false) => shell_failure_message("Disabling", package, &text),
    },
    raw: text,
  })
}

/// `pm path PACKAGE`, used only as an existence check.
///
/// Captured: exit 1 and no output for a package that is not installed, one
/// `package:/data/app/…/base.apk` line per APK for one that is. A split app
/// prints several, which is why this answers a boolean and not a path.
pub async fn is_installed(
  adb: &Adb,
  serial: &Serial,
  package: &str,
  user: UserId,
) -> Result<bool, AppsError> {
  validate_package_name(package)?;
  let mut args = vec!["pm".to_string(), "path".to_string()];
  push_user(&mut args, user);
  args.push(package.to_string());
  let (code, text) = run_shell(adb, serial, &args).await?;
  Ok(code == Some(0) && text.contains("package:"))
}

/// Find the activity to launch for a package.
pub async fn resolve_launch_activity(
  adb: &Adb,
  serial: &Serial,
  package: &str,
  user: UserId,
) -> Result<ResolvedActivity, AppsError> {
  validate_package_name(package)?;
  let args = resolve_activity_args(package, user);
  let (_, text) = run_shell(adb, serial, &args).await?;
  Ok(parse_resolved_activity(&text))
}

/// Start an app: resolve its launcher activity, then `am start -W -n` it.
///
/// Every failure here names something real. "No launchable activity" is
/// distinguished from "not installed", which is distinguished from "the
/// activity does not exist", because all three look identical to a caller that
/// only checks the exit code.
pub async fn launch(
  adb: &Adb,
  serial: &Serial,
  package: &str,
  component: Option<&str>,
  user: UserId,
) -> Result<LaunchResult, AppsError> {
  validate_package_name(package)?;
  let component = match component {
    Some(explicit) => {
      let normalized = normalize_component(package, explicit);
      validate_component(&normalized)?;
      normalized
    }
    None => match resolve_launch_activity(adb, serial, package, user).await? {
      ResolvedActivity::Found(found) => found,
      ResolvedActivity::None => {
        let installed = is_installed(adb, serial, package, user).await?;
        return Ok(LaunchResult {
          component: None,
          outcome: LaunchOutcome::default(),
          message: if installed {
            format!(
              "{package} has no launcher activity, so there is nothing to open. Libraries, test \
               APKs and service-only apps are like this."
            )
          } else {
            format!("{package} is not installed on this device.")
          },
        });
      }
    },
  };
  let args = launch_args(&component, user);
  let (_, text) = run_shell(adb, serial, &args).await?;
  let outcome = parse_launch(&text);
  let message = if let Some(error) = &outcome.error {
    format!("{package} did not start: {error}")
  } else if let Some(warning) = &outcome.warning {
    format!("{package} was already running: {warning}")
  } else if outcome.started {
    match outcome.activity.as_deref() {
      Some(activity) => format!("Started {activity}."),
      None => format!("Started {package}."),
    }
  } else {
    shell_failure_message("Starting", package, &text)
  };
  Ok(LaunchResult {
    component: Some(component),
    outcome,
    message,
  })
}

/// What [`launch`] did.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LaunchResult {
  /// The component that was actually asked for, when one could be found.
  pub component: Option<String>,
  pub outcome: LaunchOutcome,
  pub message: String,
}

#[cfg(test)]
mod tests {
  use super::*;

  // -- argv ----------------------------------------------------------------

  /// `pm clear [--user USER_ID] [--cache-only] PACKAGE`, from `pm help`.
  #[test]
  fn clear_argv_matches_the_devices_own_usage_line() {
    assert_eq!(
      clear_args("com.a", false, None),
      vec!["pm", "clear", "com.a"]
    );
    assert_eq!(
      clear_args("com.a", true, Some(0)),
      vec!["pm", "clear", "--user", "0", "--cache-only", "com.a"]
    );
  }

  #[test]
  fn force_stop_argv_matches_am_help() {
    assert_eq!(
      force_stop_args("com.a", None),
      vec!["am", "force-stop", "com.a"]
    );
    assert_eq!(
      force_stop_args("com.a", Some(10)),
      vec!["am", "force-stop", "--user", "10", "com.a"]
    );
  }

  /// `disable-user`, not `disable`: plain `disable` needs a privileged caller,
  /// so choosing it would break this feature for every third-party app.
  #[test]
  fn disabling_uses_the_verb_the_shell_is_actually_allowed_to_run() {
    assert_eq!(
      set_enabled_args("com.a", false, None),
      vec!["pm", "disable-user", "com.a"]
    );
    assert_eq!(
      set_enabled_args("com.a", true, None),
      vec!["pm", "enable", "com.a"]
    );
  }

  #[test]
  fn resolve_and_launch_argv_are_what_was_captured_live() {
    assert_eq!(
      resolve_activity_args("com.whatsapp", None),
      vec![
        "cmd",
        "package",
        "resolve-activity",
        "--brief",
        "com.whatsapp"
      ]
    );
    assert_eq!(
      launch_args("com.whatsapp/.Main", None),
      vec!["am", "start", "-W", "-n", "com.whatsapp/.Main"]
    );
    assert_eq!(
      launch_args("com.a/.B", Some(0)),
      vec!["am", "start", "-W", "--user", "0", "-n", "com.a/.B"]
    );
  }

  #[test]
  fn a_bare_class_name_gets_its_package_prefixed() {
    assert_eq!(normalize_component("com.a", ".Main"), "com.a/.Main");
    assert_eq!(
      normalize_component("com.a", "com.a.Main"),
      "com.a/com.a.Main"
    );
    assert_eq!(
      normalize_component("com.a", "com.b/.Other"),
      "com.b/.Other",
      "an explicit component is left alone"
    );
  }

  #[test]
  fn a_component_that_am_would_misread_is_refused() {
    assert!(validate_component("com.whatsapp/.Main").is_ok());
    assert!(validate_component("com.a/com.a.Main$Inner").is_ok());
    assert!(validate_component("").is_err());
    assert!(validate_component("   ").is_err());
    let error = validate_component("-D com.a/.Main").expect_err("leading dash");
    assert!(error.to_string().contains("options"), "{error}");
    assert!(validate_component("com.a/.Main; rm -rf /").is_err());
    assert!(validate_component("com.a b/.Main").is_err());
  }

  // -- resolve-activity ----------------------------------------------------

  /// Captured verbatim from `cmd package resolve-activity --brief
  /// com.whatsapp` on this machine.
  #[test]
  fn a_real_brief_resolution_yields_the_component() {
    let text = "priority=0 preferredOrder=0 match=0x108000 specificIndex=-1 isDefault=false\n\
                com.whatsapp/.Main";
    assert_eq!(
      parse_resolved_activity(text),
      ResolvedActivity::Found("com.whatsapp/.Main".to_string())
    );
  }

  /// The trap: this exits **0**. Captured for `com.voidhum.fpprobe`, a real
  /// installed app with no LAUNCHER intent filter.
  #[test]
  fn no_activity_found_is_a_normal_answer_not_a_failure() {
    assert_eq!(
      parse_resolved_activity("No activity found"),
      ResolvedActivity::None
    );
    assert_eq!(parse_resolved_activity(""), ResolvedActivity::None);
    assert_eq!(parse_resolved_activity("   \n\n"), ResolvedActivity::None);
  }

  #[test]
  fn the_key_value_preamble_is_never_mistaken_for_a_component() {
    let text = "priority=0 preferredOrder=0 match=0x108000 specificIndex=-1 isDefault=true";
    assert_eq!(parse_resolved_activity(text), ResolvedActivity::None);
  }

  #[test]
  fn a_device_that_prints_only_the_component_still_parses() {
    assert_eq!(
      parse_resolved_activity("com.android.settings/.Settings\n"),
      ResolvedActivity::Found("com.android.settings/.Settings".to_string())
    );
  }

  // -- am start ------------------------------------------------------------

  /// Captured verbatim from `am start -W -n com.android.settings/.Settings`
  /// while Settings was already open.
  #[test]
  fn a_launch_of_an_already_running_app_is_reported_as_a_warning_not_a_failure() {
    let text = "Starting: Intent { cmp=com.android.settings/.Settings }\n\
                Warning: Activity not started, intent has been delivered to currently running \
                top-most instance.\n\
                Status: ok\n\
                LaunchState: UNKNOWN (0)\n\
                Activity: com.android.settings/.homepage.SettingsHomepageActivity\n\
                TotalTime: 0\n\
                WaitTime: 7\n\
                Complete";
    let outcome = parse_launch(text);
    assert!(outcome.started);
    assert_eq!(
      outcome.activity.as_deref(),
      Some("com.android.settings/.homepage.SettingsHomepageActivity"),
      "the activity that came up is not the one that was asked for"
    );
    assert_eq!(outcome.total_time_ms, Some(0));
    assert_eq!(outcome.wait_time_ms, Some(7));
    assert!(outcome.warning.is_some());
    assert_eq!(outcome.error, None);
  }

  /// Captured verbatim from `am start -n com.nope.nope/.Main`, exit 1.
  #[test]
  fn a_launch_of_a_missing_component_carries_the_devices_own_reason() {
    let text = "Starting: Intent { cmp=com.nope.nope/.Main }\n\
                Error type 3\n\
                Error: Activity class {com.nope.nope/com.nope.nope.Main} does not exist.";
    let outcome = parse_launch(text);
    assert!(!outcome.started);
    assert_eq!(
      outcome.error.as_deref(),
      Some("Activity class {com.nope.nope/com.nope.nope.Main} does not exist.")
    );
  }

  /// Captured from `am start -n …` without `-W`: no `Status:` line at all.
  #[test]
  fn a_launch_without_the_wait_flag_falls_back_to_the_absence_of_an_error() {
    let outcome = parse_launch("Starting: Intent { cmp=com.android.settings/.Settings }");
    assert!(outcome.started);
    assert_eq!(outcome.activity, None);
  }

  #[test]
  fn a_silent_launch_is_not_reported_as_started() {
    assert!(!parse_launch("").started);
  }

  /// If a device ever printed both, the error wins. Reporting a launch that did
  /// not happen is the worse failure.
  #[test]
  fn an_error_line_overrides_a_status_ok() {
    let outcome = parse_launch(
      "Starting: Intent { cmp=com.a/.B }\n\
       Status: ok\n\
       Error: Activity class {com.a/com.a.B} does not exist.",
    );
    assert!(!outcome.started, "{outcome:?}");
    assert!(outcome.error.is_some());
  }

  // -- enable / disable ----------------------------------------------------

  /// Both lines captured verbatim.
  #[test]
  fn the_new_state_line_is_read_for_both_directions() {
    assert_eq!(
      parse_enabled_state("Package com.voidhum.fpprobe new state: disabled-user"),
      Some(EnabledState::DisabledUser)
    );
    assert_eq!(
      parse_enabled_state("Package com.voidhum.fpprobe new state: enabled"),
      Some(EnabledState::Enabled)
    );
    assert_eq!(
      parse_enabled_state("Package com.a new state: disabled"),
      Some(EnabledState::Disabled)
    );
    assert_eq!(
      parse_enabled_state("Package com.a new state: disabled-until-used"),
      Some(EnabledState::Other("disabled-until-used".to_string()))
    );
    assert_eq!(parse_enabled_state("something else"), None);
    assert_eq!(parse_enabled_state(""), None);
  }

  // -- stack traces --------------------------------------------------------

  /// The sixteen lines captured verbatim from `pm disable-user com.nope.nope`
  /// (exit 255), trimmed to the shape the parser has to handle.
  const UNKNOWN_PACKAGE_TRACE: &str = "\n\
Exception occurred while executing 'disable-user':\n\
java.lang.IllegalArgumentException: Unknown package: com.nope.nope\n\
\tat com.android.server.pm.PackageManagerService.setEnabledSettings(PackageManagerService.java:3946)\n\
\tat com.android.server.pm.PackageManagerService$IPackageManagerImpl.setApplicationEnabledSetting(PackageManagerService.java:5880)\n\
\tat android.os.Binder.execTransact(Binder.java:1365)\n";

  #[test]
  fn a_java_stack_trace_becomes_the_one_line_that_matters() {
    assert_eq!(
      parse_shell_exception(UNKNOWN_PACKAGE_TRACE).as_deref(),
      Some("Unknown package: com.nope.nope"),
      "the exception class name tells a user nothing and is dropped"
    );
  }

  #[test]
  fn output_that_is_not_a_stack_trace_yields_nothing() {
    assert_eq!(parse_shell_exception("Failed"), None);
    assert_eq!(parse_shell_exception(""), None);
    assert_eq!(parse_shell_exception("Success"), None);
  }

  #[test]
  fn an_exception_with_no_detail_line_does_not_panic() {
    assert_eq!(
      parse_shell_exception("Exception occurred while executing 'x':"),
      None
    );
  }

  #[test]
  fn a_failure_message_names_the_verb_the_package_and_the_reason() {
    let message = shell_failure_message("Disabling", "com.nope.nope", UNKNOWN_PACKAGE_TRACE);
    assert!(message.contains("Disabling"), "{message}");
    assert!(message.contains("com.nope.nope"), "{message}");
    assert!(message.contains("Unknown package"), "{message}");
    assert!(!message.contains("PackageManagerService.java"), "{message}");
  }

  /// Captured: `pm clear com.nope.nope` prints exactly `Failed` and exits 1.
  #[test]
  fn a_one_word_failure_is_still_reported_with_its_context() {
    let message = shell_failure_message("Clearing data", "com.nope.nope", "Failed");
    assert_eq!(message, "Clearing data failed for com.nope.nope: Failed");
  }

  /// The worst case: the device says nothing at all. The message must still
  /// name what was attempted rather than being the word "failed".
  #[test]
  fn silence_still_produces_an_actionable_sentence() {
    let message = shell_failure_message("Stopping", "com.a", "");
    assert!(message.contains("Stopping"), "{message}");
    assert!(message.contains("com.a"), "{message}");
    assert!(message.contains("printed nothing"), "{message}");
  }
}
