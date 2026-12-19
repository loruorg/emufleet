//! Clipboard: what actually exists, and what this module refuses to pretend.
//!
//! # The short version
//!
//! **On API 36 there is no adb route to the guest clipboard, in either
//! direction.** Not a permission problem, not a root problem — the interfaces
//! are simply not implemented. Every route was tried on a live Pixel_9a and
//! every one of them **exits zero while doing nothing**, which is why this
//! module ships a probe and an explanation instead of a switch.
//!
//! ```text
//! $ adb -s emulator-5554 shell cmd clipboard help
//! No shell command implementation.                    ← EXIT STATUS 0
//!
//! $ adb -s emulator-5554 shell cmd clipboard get-primary
//! No shell command implementation.                    ← EXIT STATUS 0
//!
//! $ adb -s emulator-5554 shell cmd clipboard set-primary hello
//! No shell command implementation.                    ← EXIT STATUS 0
//!
//! $ adb -s emulator-5554 shell dumpsys clipboard | wc -c
//! 0                                                    ← EXIT STATUS 0
//! $ adb -s emulator-5554 shell dumpsys clipboard -a | wc -c
//! 0                                                    ← EXIT STATUS 0
//! ```
//!
//! The service is registered — `service list` shows
//! `103 clipboard: [android.content.IClipboard]` and `service check clipboard`
//! answers `Service clipboard: found` — it just has no shell surface. Calling
//! the binder directly was tried and rejected as a route:
//!
//! ```text
//! $ adb -s emulator-5554 shell service call clipboard 1
//! Result: Parcel(fffffffd 00000008 006f004e 00690020 '....N.o. .i.'  … )
//! ```
//!
//! That is an exception parcel, not a clip. Transaction numbers on
//! `IClipboard` are ordinal, unpublished and change between Android releases,
//! so hard-coding one is guessing at an API — it would break on the next image
//! and, worse, would break silently by returning a different method's result.
//!
//! # The emulator's own clipboard sharing is real, and is gRPC-only
//!
//! The emulator does have host↔guest clipboard sharing: it is a QEMU pipe
//! (`android/emu/hardware/src/android/emulation/ClipboardPipe.cpp`) driven from
//! the Extended Controls UI. Its programmatic surface, from the strings in the
//! shipped `qemu-system-aarch64`, is gRPC and nothing else:
//!
//! ```text
//! /android.emulation.control.EmulatorController/getClipboard
//! /android.emulation.control.EmulatorController/setClipboard
//! /android.emulation.control.EmulatorController/streamClipboard
//! ```
//!
//! There is **no console verb** for it — the live console's own `help` lists
//! 34 commands and clipboard is not among them — and no adb route.
//!
//! The gRPC endpoint is off unless `-grpc <port>` is passed at launch, though
//! the console can start it at runtime (verified):
//!
//! ```text
//! $ adb -s emulator-5554 emu grpc 8554
//! OK: { "port": "8554" }
//! OK: gRPC endpoint available at port 8554
//! $ nc -z 127.0.0.1 8554  →  succeeded
//! ```
//!
//! Reaching those three RPCs needs a gRPC client and the generated
//! `emulator_controller` protobuf types, neither of which is in this crate. So
//! this module **does not** ship a clipboard-sync switch. A switch that stores
//! a preference and moves no text is exactly the broken control this feature
//! was told not to build, and quietly opening an unauthenticated emulator
//! control port as a side effect of a clipboard setting would be worse than
//! useless.
//!
//! # What is shipped instead
//!
//! - [`get_clipboard`] and [`set_clipboard`] **probe the routes live** rather
//!   than returning a hard-coded refusal. That is deliberate: if a future image
//!   implements `cmd clipboard`, this starts working with no code change, and
//!   until then the user gets the exact commands that were tried and the exact
//!   answers, not a shrug.
//! - [`sync_report`] answers the "turn on clipboard sync" question with the
//!   truth and the evidence.
//!
//! Typing text into the focused field is not a clipboard route and is not in
//! this module: the live screen types through the per-device input queue
//! (`send_text`), which takes any character.

use super::{Probe, SettingsError, SettingsResult};
use crate::adb::serial::Serial;
use crate::adb::shell::{self, Quoting};
use crate::adb::{Adb, SHELL_TIMEOUT};
use serde::{Deserialize, Serialize};

/// The exact answer a registered service with no shell interface gives.
/// Printed with **exit status 0**, which is what makes it dangerous.
pub const NO_SHELL_IMPLEMENTATION: &str = "No shell command implementation.";

/// The most characters one clipboard write takes.
pub const MAX_CLIPBOARD_CHARS: usize = 4096;

/// What one clipboard route answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "detail")]
pub enum RouteStatus {
  /// It answered with something usable.
  Working(String),
  /// `No shell command implementation.` — the service exists, the shell
  /// interface does not.
  NoShellImplementation,
  /// Exit zero and nothing at all, which is what `dumpsys clipboard` gives.
  Silent,
  /// It refused, and said why.
  Refused(String),
}

impl RouteStatus {
  pub fn is_working(&self) -> bool {
    matches!(self, Self::Working(_))
  }

  /// A sentence for the probe list, phrased so an empty answer does not look
  /// like a missing measurement.
  pub fn describe(&self) -> String {
    match self {
      Self::Working(text) => text.clone(),
      Self::NoShellImplementation => NO_SHELL_IMPLEMENTATION.to_string(),
      Self::Silent => "exited 0 and printed nothing".to_string(),
      Self::Refused(text) => text.clone(),
    }
  }
}

/// Classify a clipboard command's reply. Pure.
///
/// The exit code is an input but never the decision: every failure in this
/// area arrives with status 0. `No shell command implementation.` and an empty
/// answer are both successes by the shell's reckoning and both mean nothing
/// happened.
pub fn classify_clipboard_reply(text: &str, exit_code: Option<i32>) -> RouteStatus {
  let trimmed = text.trim();
  if trimmed.contains(NO_SHELL_IMPLEMENTATION) {
    return RouteStatus::NoShellImplementation;
  }
  if trimmed.is_empty() {
    return RouteStatus::Silent;
  }
  if exit_code != Some(0) {
    return RouteStatus::Refused(first_line(trimmed));
  }
  // A registered-but-unimplemented service is caught above, so anything else
  // that came back on a zero exit is a real answer.
  RouteStatus::Working(trimmed.to_string())
}

/// The clipboard picture for one device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardState {
  /// True when the guest clipboard can actually be read.
  pub read_supported: bool,
  /// True when the guest clipboard can actually be written.
  pub write_supported: bool,
  /// Every route that was tried, with the command and the answer.
  pub routes: Vec<Probe>,
  /// One paragraph the UI can show under the heading.
  pub explanation: String,
}

/// Build the state from the routes that were probed. Pure.
pub fn clipboard_state(read: &RouteStatus, write: &RouteStatus) -> ClipboardState {
  let read_supported = read.is_working();
  let write_supported = write.is_working();
  let routes = vec![
    Probe::new(
      "adb shell cmd clipboard get-primary",
      read.describe(),
      read_supported,
    ),
    Probe::new(
      "adb shell cmd clipboard set-primary <text>",
      write.describe(),
      write_supported,
    ),
    Probe::new(
      "gRPC EmulatorController/getClipboard, setClipboard",
      "the emulator's real clipboard sharing, but it needs a gRPC client this build does not have",
      false,
    ),
  ];

  let explanation = if read_supported || write_supported {
    "This device exposes the clipboard over adb.".to_string()
  } else {
    "Android does not expose the clipboard to adb on this image: the clipboard service is \
     registered but has no shell interface, and it answers every command with \"No shell command \
     implementation.\" while exiting 0. The emulator's own host/guest clipboard sharing is real \
     but reachable only over its gRPC control service, which this build has no client for. Text \
     can still be typed into the focused field."
      .to_string()
  };

  ClipboardState {
    read_supported,
    write_supported,
    routes,
    explanation,
  }
}

/// Validate text for a clipboard write. Pure.
pub fn validate_clipboard_text(text: &str) -> Result<String, SettingsError> {
  let invalid = |reason: String| SettingsError::Invalid {
    field: "text",
    value: text.chars().take(80).collect(),
    reason,
  };
  if text.is_empty() {
    return Err(invalid("there is no text to copy".to_string()));
  }
  let count = text.chars().count();
  if count > MAX_CLIPBOARD_CHARS {
    return Err(invalid(format!(
      "{count} characters; {MAX_CLIPBOARD_CHARS} is the most one write takes"
    )));
  }
  if text.contains('\0') {
    return Err(invalid("it contains a NUL character".to_string()));
  }
  Ok(text.to_string())
}

// ---------------------------------------------------------------------------
// IO
// ---------------------------------------------------------------------------

/// Ask the device whether the clipboard can be read.
async fn probe_read(adb: &Adb, serial: &Serial) -> SettingsResult<RouteStatus> {
  let captured = shell::run(
    adb,
    serial,
    &[
      "cmd".to_string(),
      "clipboard".to_string(),
      "get-primary".to_string(),
    ],
    Quoting::Quoted,
    SHELL_TIMEOUT,
  )
  .await?;
  Ok(classify_clipboard_reply(
    &captured.combined_text(),
    captured.code,
  ))
}

/// Ask the device whether the clipboard can be written, without writing to it.
///
/// `cmd clipboard help` is used rather than a real `set-primary`: a probe that
/// worked would otherwise overwrite whatever the user had copied, which is a
/// destructive side effect for a question. On this image both answer
/// identically.
async fn probe_write(adb: &Adb, serial: &Serial) -> SettingsResult<RouteStatus> {
  let captured = shell::run(
    adb,
    serial,
    &[
      "cmd".to_string(),
      "clipboard".to_string(),
      "help".to_string(),
    ],
    Quoting::Quoted,
    SHELL_TIMEOUT,
  )
  .await?;
  Ok(classify_clipboard_reply(
    &captured.combined_text(),
    captured.code,
  ))
}

/// Probe every clipboard route and describe what this device offers.
pub async fn read_state(adb: &Adb, serial: &Serial) -> SettingsResult<ClipboardState> {
  let read = probe_read(adb, serial).await?;
  let write = probe_write(adb, serial).await?;
  Ok(clipboard_state(&read, &write))
}

/// Read the device clipboard, if this image has any way to.
///
/// Probes rather than refusing outright, so a future image that implements
/// `cmd clipboard` works with no change here. On every image tested it fails,
/// and the failure carries the exact commands and answers.
pub async fn get_clipboard(adb: &Adb, serial: &Serial) -> SettingsResult<String> {
  let status = probe_read(adb, serial).await?;
  if let RouteStatus::Working(text) = status {
    return Ok(text);
  }
  let state = clipboard_state(&status, &RouteStatus::NoShellImplementation);
  Err(SettingsError::Unsupported {
    what: format!("Reading the clipboard of {serial}"),
    probed: state.routes,
  })
}

/// What a [`set_clipboard`] call actually did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetClipboardReport {
  /// How many characters were sent.
  pub characters: usize,
  /// What happened, in a sentence the UI can show as-is.
  pub message: String,
}

/// Put text on the device clipboard, if this image has a route.
///
/// A real attempt, not a stub: it probes, and uses the route if one exists.
pub async fn set_clipboard(
  adb: &Adb,
  serial: &Serial,
  text: &str,
) -> SettingsResult<SetClipboardReport> {
  let text = validate_clipboard_text(text)?;
  let characters = text.chars().count();
  let status = probe_write(adb, serial).await?;
  if !status.is_working() {
    let state = clipboard_state(&RouteStatus::NoShellImplementation, &status);
    return Err(SettingsError::Unsupported {
      what: format!("Writing to the clipboard of {serial}"),
      probed: state.routes,
    });
  }
  let captured = shell::run(
    adb,
    serial,
    &[
      "cmd".to_string(),
      "clipboard".to_string(),
      "set-primary".to_string(),
      text,
    ],
    Quoting::Quoted,
    SHELL_TIMEOUT,
  )
  .await?;
  match classify_clipboard_reply(&captured.combined_text(), captured.code) {
    RouteStatus::Working(_) | RouteStatus::Silent => Ok(SetClipboardReport {
      characters,
      message: format!("Copied {characters} characters to the clipboard of {serial}."),
    }),
    other => Err(SettingsError::Tool(format!(
      "Writing to the clipboard of {serial} failed: {}",
      other.describe()
    ))),
  }
}

/// The answer to "turn clipboard sync on".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardSyncReport {
  /// What the user asked for. Remembered so the UI can show it back.
  pub requested: bool,
  /// Whether host↔guest clipboard sync is actually running. Always false on
  /// every emulator build tested, and this says so rather than implying a
  /// pending state that will never resolve.
  pub effective: bool,
  /// Why `effective` is what it is.
  pub blocked_by: Option<String>,
  /// Every route, with its evidence.
  pub routes: Vec<Probe>,
}

/// Report honestly on clipboard sync. Pure.
///
/// There is no toggle here on purpose. Storing a preference that moves no text
/// and rendering it as a switch is precisely the broken control this feature
/// was told not to ship, so the report is shaped for a UI that shows an
/// explanation, not a switch: `effective` is false, `blocked_by` says why, and
/// `routes` shows the work.
pub fn sync_report(requested: bool) -> ClipboardSyncReport {
  ClipboardSyncReport {
    requested,
    effective: false,
    blocked_by: Some(
      "Host and guest clipboard sharing on the Android emulator runs over its gRPC \
       EmulatorController service (getClipboard, setClipboard, streamClipboard). There is no adb \
       or console command for it, and this build has no gRPC client, so it cannot be switched on \
       from here yet."
        .to_string(),
    ),
    routes: vec![
      Probe::new(
        "adb shell cmd clipboard …",
        "No shell command implementation. (exit 0)",
        false,
      ),
      Probe::new("adb shell dumpsys clipboard", "", false),
      Probe::new(
        "emulator console: help",
        "34 commands, none of them clipboard",
        false,
      ),
      Probe::new(
        "gRPC EmulatorController/streamClipboard",
        "exists in the emulator binary; needs -grpc <port> and a client this build does not have",
        false,
      ),
    ],
  }
}

fn first_line(text: &str) -> String {
  text
    .lines()
    .map(str::trim)
    .find(|line| !line.is_empty())
    .unwrap_or("(no output)")
    .to_string()
}

#[cfg(test)]
mod tests {
  use super::*;

  // -- reply classification ----------------------------------------------
  //
  // Every fixture below is verbatim device output.

  /// The reply that exits 0 while doing nothing. If this is ever read as a
  /// success, the whole feature silently lies.
  #[test]
  fn the_unimplemented_service_reply_is_not_a_success_despite_exit_zero() {
    let status = classify_clipboard_reply("No shell command implementation.", Some(0));
    assert_eq!(status, RouteStatus::NoShellImplementation);
    assert!(!status.is_working());
  }

  /// `dumpsys clipboard` prints zero bytes and exits 0.
  #[test]
  fn an_empty_reply_on_a_zero_exit_is_not_a_success_either() {
    let status = classify_clipboard_reply("", Some(0));
    assert_eq!(status, RouteStatus::Silent);
    assert!(!status.is_working());
    assert_eq!(
      classify_clipboard_reply("   \n ", Some(0)),
      RouteStatus::Silent
    );
  }

  /// The forward-looking half: if an image ever implements this, the probe has
  /// to notice rather than stay hard-coded to "no".
  #[test]
  fn a_real_answer_is_recognised_as_working() {
    let status = classify_clipboard_reply("hello from the guest", Some(0));
    assert_eq!(
      status,
      RouteStatus::Working("hello from the guest".to_string())
    );
    assert!(status.is_working());
  }

  #[test]
  fn a_non_zero_exit_with_text_is_a_refusal_and_keeps_the_first_line() {
    assert_eq!(
      classify_clipboard_reply("Exception: nope\n\tat android.Foo", Some(255)),
      RouteStatus::Refused("Exception: nope".to_string())
    );
  }

  /// The unimplemented marker wins even on a non-zero exit: it is the more
  /// specific fact.
  #[test]
  fn the_unimplemented_marker_is_recognised_whatever_the_exit_code() {
    assert_eq!(
      classify_clipboard_reply("No shell command implementation.", Some(1)),
      RouteStatus::NoShellImplementation
    );
    assert_eq!(
      classify_clipboard_reply("No shell command implementation.", None),
      RouteStatus::NoShellImplementation
    );
  }

  #[test]
  fn every_status_describes_itself_without_going_blank() {
    for status in [
      RouteStatus::Working("x".to_string()),
      RouteStatus::NoShellImplementation,
      RouteStatus::Silent,
      RouteStatus::Refused("boom".to_string()),
    ] {
      assert!(!status.describe().trim().is_empty(), "{status:?}");
    }
    assert!(RouteStatus::Silent.describe().contains("printed nothing"));
  }

  // -- state --------------------------------------------------------------

  #[test]
  fn the_real_device_state_reports_no_clipboard_and_says_why() {
    let state = clipboard_state(
      &RouteStatus::NoShellImplementation,
      &RouteStatus::NoShellImplementation,
    );
    assert!(!state.read_supported);
    assert!(!state.write_supported);
    assert!(
      state
        .explanation
        .contains("No shell command implementation")
    );
    assert!(state.explanation.contains("gRPC"));
  }

  /// The explanation must not blame permissions or root: it is neither, and
  /// sending the user hunting for a permission they cannot grant is the whole
  /// failure mode this area is prone to.
  #[test]
  fn the_explanation_does_not_blame_root_or_permissions() {
    let state = clipboard_state(
      &RouteStatus::NoShellImplementation,
      &RouteStatus::NoShellImplementation,
    );
    let lower = state.explanation.to_ascii_lowercase();
    assert!(!lower.contains("permission"), "{}", state.explanation);
    assert!(!lower.contains("root"), "{}", state.explanation);
  }

  #[test]
  fn a_working_route_flips_the_state_and_the_explanation() {
    let state = clipboard_state(
      &RouteStatus::Working("copied text".to_string()),
      &RouteStatus::Working("ok".to_string()),
    );
    assert!(state.read_supported);
    assert!(state.write_supported);
    assert!(state.explanation.contains("exposes the clipboard"));
  }

  #[test]
  fn every_route_is_listed_with_its_command_so_the_user_can_run_it() {
    let state = clipboard_state(
      &RouteStatus::NoShellImplementation,
      &RouteStatus::NoShellImplementation,
    );
    let commands: Vec<&str> = state.routes.iter().map(|p| p.command.as_str()).collect();
    assert!(
      commands
        .iter()
        .any(|c| c.contains("cmd clipboard get-primary"))
    );
    assert!(
      commands
        .iter()
        .any(|c| c.contains("cmd clipboard set-primary"))
    );
    assert!(commands.iter().any(|c| c.contains("EmulatorController")));
    assert!(state.routes.iter().all(|p| !p.usable));
  }

  // -- clipboard text validation -----------------------------------------

  #[test]
  fn any_text_up_to_the_limit_is_accepted() {
    for text in ["hello", "ünïcøde", "日本語", "a%sb", "a\nb", "a; rm -rf /"] {
      assert_eq!(validate_clipboard_text(text).expect("valid"), text);
    }
    assert!(validate_clipboard_text(&"a".repeat(MAX_CLIPBOARD_CHARS)).is_ok());
  }

  #[test]
  fn empty_over_long_and_nul_text_is_refused() {
    assert!(validate_clipboard_text("").is_err());
    assert!(validate_clipboard_text("a\0b").is_err());
    let error = validate_clipboard_text(&"a".repeat(MAX_CLIPBOARD_CHARS + 1)).unwrap_err();
    assert!(error.to_string().contains(&MAX_CLIPBOARD_CHARS.to_string()));
    let SettingsError::Invalid { value, .. } = error else {
      panic!("expected Invalid");
    };
    assert!(value.len() <= 80);
  }

  // -- sync report --------------------------------------------------------

  /// The control that is deliberately not a toggle. It must never claim to be
  /// on, and it must say why.
  #[test]
  fn sync_is_never_reported_as_effective_and_always_explains_itself() {
    for requested in [true, false] {
      let report = sync_report(requested);
      assert_eq!(report.requested, requested);
      assert!(
        !report.effective,
        "clipboard sync must never claim to be running"
      );
      let blocked = report.blocked_by.expect("a reason is mandatory");
      assert!(blocked.contains("gRPC"), "{blocked}");
      assert!(blocked.contains("EmulatorController"), "{blocked}");
      assert!(!report.routes.is_empty());
      assert!(
        report.routes.iter().all(|probe| !probe.usable),
        "no route is usable, and none may be shown as such"
      );
    }
  }

  #[test]
  fn the_sync_routes_name_the_console_as_having_no_clipboard_command() {
    let report = sync_report(true);
    let console = report
      .routes
      .iter()
      .find(|probe| probe.command.contains("console"))
      .expect("the console was checked and must be listed");
    assert!(
      console.answer.contains("none of them clipboard"),
      "{console:?}"
    );
  }

  #[test]
  fn reports_serialise_as_camel_case_for_the_frontend() {
    let json = serde_json::to_string(&sync_report(true)).expect("serialize");
    assert!(json.contains("\"effective\":false"), "{json}");
    assert!(json.contains("\"blockedBy\""), "{json}");

    let json = serde_json::to_string(&SetClipboardReport {
      characters: 5,
      message: "x".to_string(),
    })
    .expect("serialize");
    assert!(json.contains("\"characters\":5"), "{json}");
  }

  #[test]
  fn a_clipboard_state_serialises_with_the_flags_the_ui_branches_on() {
    let json = serde_json::to_string(&clipboard_state(
      &RouteStatus::NoShellImplementation,
      &RouteStatus::NoShellImplementation,
    ))
    .expect("serialize");
    assert!(json.contains("\"readSupported\":false"), "{json}");
    assert!(json.contains("\"writeSupported\":false"), "{json}");
  }

  #[test]
  fn first_line_never_returns_a_blank() {
    assert_eq!(first_line("  \n\n"), "(no output)");
    assert_eq!(first_line("\n  boom  \nmore"), "boom");
  }
}
