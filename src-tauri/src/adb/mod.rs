//! The `adb` service layer: one place that knows how to talk to a device.
//!
//! Before this module, `adb` was invoked ad hoc from `emulator.rs` (four boot
//! probes) and from `fingerprint/` (a dozen `shell` calls and an install), each
//! with its own idea of quoting, timeouts and what an error looks like. Eight
//! more features are about to need it. This is the single surface they share.
//!
//! # The rules this module exists to enforce
//!
//! **Every spawn goes through [`crate::runtime::proc::hidden_command`].** That
//! is what stops Windows allocating a console window for each of the dozens of
//! `adb` calls a minute the fleet makes, and it is not optional.
//!
//! **Every call has a deadline and is reaped.** `adb` blocks forever when its
//! server is wedged or a transport is half-open. [`capture`] enforces the
//! deadline itself and kills *and waits on* the child, so a hung `adb` costs a
//! timeout instead of a leaked process.
//!
//! **Nothing here reads a pipe only after the child exits.**
//! [`crate::runtime::proc::run`] drains stdout once the process is gone, which
//! is correct for the one-token answers it was written for and fatal here: a
//! 1.4 MB `screencap` fills the 64 KiB pipe buffer, the child blocks writing,
//! and the call can only ever end at the deadline. [`capture`] drains both
//! pipes on their own threads while the wait runs.
//!
//! # `shell` versus `exec-out`, measured rather than assumed
//!
//! Verified on this machine against platform-tools 36.0.0-13206524 and a
//! Pixel_9a AVD (`android-36/google_apis_playstore/arm64-v8a`):
//!
//! | invocation | bytes for `echo hi` | remote exit code | streams |
//! |---|---|---|---|
//! | `adb shell echo hi` | `68 69 0a` | propagated (`exit 7` → 7) | stdout and stderr separate |
//! | `adb shell -tt echo hi` | `68 69 0d 0a` | propagated | merged onto a pty |
//! | `adb exec-out echo hi` | `68 69 0a` | **lost** (`exit 7` → 0) | **merged into stdout** |
//!
//! and the payload that matters:
//!
//! ```text
//! adb -s emulator-5554 shell    screencap -p  → 1395252 bytes, "PNG image data, 1080 x 2424"
//! adb -s emulator-5554 exec-out screencap -p  → 1395252 bytes, "PNG image data, 1080 x 2424"
//! adb -s emulator-5554 shell -tt screencap -p → 1401116 bytes, "data"   ← 5864 injected CRs
//! ```
//!
//! So the widely-repeated "`adb shell` mangles `\r\n`" is *conditional*: the
//! corruption comes from **pty allocation**, and modern adb only allocates one
//! when `-t`/`-tt` is given or stdout is a terminal. Every spawn here writes to
//! a pipe, so no pty is ever allocated by accident — but that is a property of
//! how we spawn, not a guarantee about the flag. The rules this module ships,
//! and enforces in code:
//!
//! - **Binary payloads use `exec-out`** ([`shell::exec_out`]). It can never
//!   allocate a pty, on any adb version or any device, so the bytes are the
//!   bytes. The price is real and documented: the remote **stderr is merged
//!   into the payload** and the remote **exit code is lost**, so a binary
//!   result must be validated by its own content (a PNG magic number), never
//!   by a status.
//! - **Text uses `shell`** ([`shell::run`]), which keeps the streams apart and
//!   propagates the remote exit code — the two things `exec-out` throws away.
//! - **`-t` and `-tt` are refused** ([`shell::PTY_FLAGS`]). There is no case in
//!   this app that wants a pty, and passing one silently corrupts output.
//!
//! # Layout
//!
//! - [`parse`] — pure parsers, unit-tested against captured real output.
//! - [`serial`] — serial validation, and the ownership check every destructive
//!   operation is gated on.
//! - [`shell`] — `shell` and `exec-out`, with device-shell quoting.
//! - [`install`] — install, uninstall, package listing and package info.
//! - [`transfer`] — `push` and `pull`.
//! - [`forward`] — `forward` and `reverse`.
//! - [`stream`] — long-running output (logcat, screenrecord) with a bounded
//!   buffer and guaranteed cleanup.

pub mod forward;
pub mod install;
pub mod parse;
pub mod serial;
pub mod shell;
pub mod stream;
pub mod transfer;

use crate::runtime::proc::{self, RunError};
use crate::sdk;
use serial::{Serial, SerialError};
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// A question that should answer instantly: `get-state`, `emu avd name`.
pub const QUICK_TIMEOUT: Duration = Duration::from_secs(8);
/// A shell command that does real work: `pm list`, `dumpsys`, `df`.
pub const SHELL_TIMEOUT: Duration = Duration::from_secs(60);
/// An install, which moves hundreds of megabytes. A file transfer takes a
/// deadline from its size instead; see [`transfer::deadline_for`].
pub const TRANSFER_TIMEOUT: Duration = Duration::from_secs(600);
/// How long to wait for a transport to appear, or to come back after `adb root`.
pub const WAIT_FOR_DEVICE_TIMEOUT: Duration = Duration::from_secs(120);

/// Everything that can go wrong on the way to an answer.
///
/// Typed rather than stringly so callers can branch. `ProductionBuild` in
/// particular is a *permanent* property of a `google_apis_playstore` image and
/// several features have to tell it apart from a transient failure.
#[derive(Debug)]
pub enum AdbError {
  /// No Android SDK, so there is no `adb` to run.
  NoSdk,
  /// The serial was malformed, or did not belong to the AVD it was supposed to.
  Serial(SerialError),
  /// `adb` could not be started, timed out, or could not be waited on.
  Launch(RunError),
  /// `adb` ran and refused. `stderr` is the reason it gave.
  Failed {
    verb: String,
    code: Option<i32>,
    message: String,
  },
  /// The device is not in a state where a command can run.
  NotReady { serial: String, state: String },
  /// `adb root` was refused because the image is a production build. Every
  /// `google_apis_playstore` system image is one, permanently.
  ProductionBuild { serial: String },
  /// Output arrived but could not be made sense of.
  Unparsable { verb: String, detail: String },
  /// A caller-supplied argument was rejected before anything was spawned.
  Rejected(String),
  /// Host-side IO: reading a pulled file, writing a captured payload.
  Io(String),
  /// The user stopped a transfer before it finished.
  Stopped { verb: String },
}

impl fmt::Display for AdbError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::NoSdk => write!(f, "No Android SDK detected. Run bootstrap first."),
      Self::Serial(e) => write!(f, "{e}"),
      Self::Launch(e) => write!(f, "adb could not run: {e}"),
      Self::Failed {
        verb,
        code,
        message,
      } => match code {
        Some(code) => write!(f, "adb {verb} failed ({code}): {message}"),
        None => write!(f, "adb {verb} failed: {message}"),
      },
      Self::NotReady { serial, state } => {
        write!(f, "{serial} is {state}, not ready for commands.")
      }
      Self::ProductionBuild { serial } => write!(
        f,
        "{serial} runs a production build (a Play Store system image), where adbd refuses to \
         restart as root. This is permanent for this image, not a transient failure."
      ),
      Self::Unparsable { verb, detail } => {
        write!(f, "could not read the output of adb {verb}: {detail}")
      }
      Self::Rejected(reason) => write!(f, "{reason}"),
      Self::Io(e) => write!(f, "{e}"),
      Self::Stopped { verb } => write!(f, "adb {verb} was stopped before it finished."),
    }
  }
}

impl std::error::Error for AdbError {}

impl From<SerialError> for AdbError {
  fn from(error: SerialError) -> Self {
    Self::Serial(error)
  }
}

impl From<RunError> for AdbError {
  fn from(error: RunError) -> Self {
    Self::Launch(error)
  }
}

/// Commands hand the frontend a string, so this is the one conversion they need.
impl From<AdbError> for String {
  fn from(error: AdbError) -> Self {
    error.to_string()
  }
}

/// Both streams of a finished run, as raw bytes.
///
/// Re-exported from [`crate::runtime::proc`], which is the crate's one place a
/// child process is created and drained. It used to be defined here, beside a
/// second, weaker capture in `proc` that read its pipes only after the child
/// exited; the two have been folded together so `screencap`'s 1.4 MB and
/// `aapt2 dump badging`'s manifest dump cannot deadlock whichever one a caller
/// happens to reach for.
pub use crate::runtime::proc::Captured;

impl Captured {
  /// Turn a non-zero exit into an [`AdbError::Failed`] carrying whatever `adb`
  /// said.
  ///
  /// An inherent method on a type from another module of this crate, which
  /// Rust allows and which is the point: the *shape* of a captured run is
  /// `proc`'s, and what a non-zero `adb` exit means is this module's.
  pub fn require(self, verb: &str) -> Result<Self, AdbError> {
    if self.success() {
      return Ok(self);
    }
    let message = self.combined_text();
    Err(AdbError::Failed {
      verb: verb.to_string(),
      code: self.code,
      message: if message.is_empty() {
        "no output".to_string()
      } else {
        message
      },
    })
  }
}

/// [`crate::runtime::proc::capture`], with its failure in this module's
/// vocabulary.
pub fn capture(command: Command, timeout: Duration) -> Result<Captured, AdbError> {
  proc::capture(command, timeout).map_err(AdbError::from)
}

/// [`crate::runtime::proc::capture_async`], with its failure in this module's
/// vocabulary.
pub async fn capture_async(command: Command, timeout: Duration) -> Result<Captured, AdbError> {
  proc::capture_async(command, timeout)
    .await
    .map_err(AdbError::from)
}

/// Refuse a command for a paused device at once. adb keeps a paused
/// device's transport, so the command would wait until the device resumes.
pub fn refuse_if_paused(serial: &Serial) -> Result<(), AdbError> {
  match crate::vmstate::refusal(serial.as_str()) {
    Some(reason) => Err(AdbError::Rejected(reason)),
    None => Ok(()),
  }
}

/// A resolved `adb` executable, and the only thing that builds a `Command` for
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adb {
  executable: PathBuf,
}

impl Adb {
  /// Use a specific `adb` binary.
  ///
  /// `#[cfg(test)]` because it exists only so a test can name an executable
  /// that need not be on this machine — every real caller resolves adb through
  /// [`Self::for_sdk`] or [`Self::detect`], and a production path that picks
  /// its own adb binary would bypass the SDK the rest of the app is using.
  #[cfg(test)]
  pub fn at(executable: PathBuf) -> Self {
    Self { executable }
  }

  /// The `adb` inside a known SDK.
  pub fn for_sdk(sdk_path: &Path) -> Self {
    Self {
      executable: sdk::get_adb_path(sdk_path),
    }
  }

  /// The `adb` inside whichever SDK this machine has.
  pub fn detect() -> Result<Self, AdbError> {
    sdk::detect_sdk()
      .map(|sdk_path| Self::for_sdk(&sdk_path))
      .ok_or(AdbError::NoSdk)
  }

  /// A bare `adb` invocation, with no `-s`.
  ///
  /// `ADB_LOCAL_TRANSPORT_MAX_PORT` is set on every call, by the managed
  /// environment `proc::hidden_command` applies: a stock adb server scans only
  /// 5554..=5584 for emulators, and the port pool hands out up to 5682. The
  /// variable is read by the *server* at startup, so it only takes effect when
  /// this call is the one that starts it — which is exactly why the pool
  /// allocates the low ports first.
  pub fn command(&self) -> Command {
    proc::hidden_command(&self.executable)
  }

  /// An `adb` invocation aimed at one device.
  pub fn targeted(&self, serial: &Serial) -> Command {
    let mut command = self.command();
    command.arg("-s").arg(serial.as_str());
    command
  }

  /// Run an `adb` verb against one device and capture both streams.
  pub async fn run(
    &self,
    serial: &Serial,
    args: &[&str],
    timeout: Duration,
  ) -> Result<Captured, AdbError> {
    // `emu` goes to the emulator console, which answers while the guest is
    // paused.
    if args.first() != Some(&"emu") {
      refuse_if_paused(serial)?;
    }
    let mut command = self.targeted(serial);
    command.args(args);
    capture_async(command, timeout).await
  }

  /// Run a global `adb` verb (no `-s`) and capture both streams.
  pub async fn run_global(&self, args: &[&str], timeout: Duration) -> Result<Captured, AdbError> {
    let mut command = self.command();
    command.args(args);
    capture_async(command, timeout).await
  }

  /// `adb devices -l`.
  pub async fn devices(&self) -> Result<Vec<parse::AttachedDevice>, AdbError> {
    let captured = self
      .run_global(&["devices", "-l"], QUICK_TIMEOUT)
      .await?
      .require("devices")?;
    Ok(parse::parse_devices(&captured.stdout_text()))
  }

  /// `adb -s <serial> wait-for-device`, with a deadline of our own.
  ///
  /// `adb wait-for-device` has **no timeout**: told to wait for a serial that
  /// will never appear it blocks until the process is killed. The deadline here
  /// is what makes it usable from a UI, and it is the reason this exists rather
  /// than callers shelling out to it directly.
  pub async fn wait_for_device(&self, serial: &Serial, timeout: Duration) -> Result<(), AdbError> {
    let captured = self
      .run(serial, &["wait-for-device"], timeout)
      .await
      .map_err(|error| match error {
        // A deadline here is a "did not come back", not an adb malfunction.
        AdbError::Launch(RunError::TimedOut(_)) => AdbError::NotReady {
          serial: serial.as_str().to_string(),
          state: format!("still absent after {}s", timeout.as_secs()),
        },
        other => other,
      })?;
    captured.require("wait-for-device")?;
    Ok(())
  }

  /// `adb -s <serial> root`, classified.
  ///
  /// The exit code is deliberately ignored. On a `google_apis_playstore` image
  /// `adb root` prints `adbd cannot run as root in production builds` **to
  /// stdout and exits 0**; anything that branches on the status concludes the
  /// device is rooted. Verified on this machine.
  ///
  /// When `adbd` really does restart, the transport disappears for a moment,
  /// and this waits for it to come back rather than handing the caller a serial
  /// that is about to stop answering — the classic source of flaky automation.
  pub async fn root(
    &self,
    serial: &Serial,
    timeout: Duration,
  ) -> Result<parse::RootOutcome, AdbError> {
    let captured = self.run(serial, &["root"], QUICK_TIMEOUT).await?;
    let outcome = parse::parse_root_outcome(&captured.combined_text());
    if outcome.needs_reconnect() {
      self.settle_transport(serial, timeout).await?;
    }
    Ok(outcome)
  }

  /// `adb -s <serial> unroot`, classified, with the same reconnection wait.
  pub async fn unroot(
    &self,
    serial: &Serial,
    timeout: Duration,
  ) -> Result<parse::UnrootOutcome, AdbError> {
    let captured = self.run(serial, &["unroot"], QUICK_TIMEOUT).await?;
    let outcome = parse::parse_unroot_outcome(&captured.combined_text());
    if outcome.needs_reconnect() {
      self.settle_transport(serial, timeout).await?;
    }
    Ok(outcome)
  }

  /// `adb -s <serial> remount`, which needs root first.
  ///
  /// Reported honestly: on the `android-36/google_apis_playstore` image this
  /// exits **127** with `/system/bin/sh: remount: inaccessible or not found`,
  /// because current adb runs `remount` *on the device* (the transport
  /// advertises the `remount_shell` feature) and that image ships no such
  /// binary. That is a refusal, not a crash, and it surfaces as
  /// [`AdbError::Failed`] carrying the message.
  pub async fn remount(&self, serial: &Serial, reboot_if_needed: bool) -> Result<String, AdbError> {
    let args: &[&str] = if reboot_if_needed {
      &["remount", "-R"]
    } else {
      &["remount"]
    };
    let captured = self.run(serial, args, SHELL_TIMEOUT).await?;
    let text = captured.combined_text();
    captured.require("remount")?;
    Ok(text)
  }

  /// Wait out an `adbd` restart.
  ///
  /// The settle sleep before the first check is not padding: the *old*
  /// transport can still answer `device` for a moment after `adb root` returns,
  /// so a check that fires immediately succeeds against a socket that is about
  /// to close and the next command lands on nothing.
  async fn settle_transport(&self, serial: &Serial, timeout: Duration) -> Result<(), AdbError> {
    tokio::time::sleep(ADB_RESTART_SETTLE).await;
    self.wait_for_device(serial, timeout).await
  }
}

/// Grace period after `adb root`/`adb unroot` before the transport is believed.
const ADB_RESTART_SETTLE: Duration = Duration::from_millis(1500);

/// How long `adb keygen` may take. An RSA-2048 pair takes well under a second;
/// the ceiling covers macOS assessing a freshly installed `adb` on its first
/// launch, which was measured at over a minute on a busy machine.
const KEYGEN_TIMEOUT: Duration = Duration::from_secs(120);

/// Make sure the managed Android user directory holds adb's key pair, and
/// return the private key's path.
///
/// The emulator injects `<user dir>/adbkey.pub` into the guest at boot, and the
/// adb server signs with `$HOME/.android/adbkey` and with `ADB_VENDOR_KEYS`.
/// `proc::ManagedEnv` points all three at the same managed file, so a device
/// booted by EmuFleet trusts the key EmuFleet's adb offers, and nothing is read
/// from or written to `~/.android`. On Unix an adb server started first makes
/// the pair itself; on Windows it cannot (adb takes its home from the profile
/// API there), so this runs before the first boot.
///
/// The pair is generated only when it is missing. Regenerating it would
/// de-authorise every device that already trusts the old key.
pub fn ensure_host_key(sdk_path: &Path) -> Result<PathBuf, String> {
  ensure_host_key_at(
    &sdk::get_adb_path(sdk_path),
    &proc::ManagedEnv::current().adb_key(),
  )
}

/// [`ensure_host_key`] with both paths explicit, for tests.
fn ensure_host_key_at(adb: &Path, key: &Path) -> Result<PathBuf, String> {
  let mut public = key.as_os_str().to_owned();
  public.push(".pub");
  let public = PathBuf::from(public);
  if key.is_file() && public.is_file() {
    return Ok(key.to_path_buf());
  }
  if let Some(parent) = key.parent() {
    std::fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
  }
  let mut command = proc::hidden_command(adb);
  command.arg("keygen").arg(key);
  let captured = proc::capture(command, KEYGEN_TIMEOUT).map_err(|e| format!("adb keygen: {e}"))?;
  if !captured.success() || !key.is_file() || !public.is_file() {
    return Err(format!(
      "adb keygen did not write {}: {}",
      key.display(),
      captured.combined_text()
    ));
  }
  Ok(key.to_path_buf())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::runtime::port_pool;
  use crate::runtime::proc::hidden_command;

  /// The same script for `sh` and for `cmd`.
  fn per_os<'a>(unix: &'a str, windows: &'a str) -> &'a str {
    if cfg!(windows) { windows } else { unix }
  }

  fn shell(script: &str) -> Command {
    #[cfg(windows)]
    {
      let mut command = hidden_command("cmd");
      command.args(["/C", script]);
      command
    }
    #[cfg(not(windows))]
    {
      let mut command = hidden_command("sh");
      command.args(["-c", script]);
      command
    }
  }

  const TEN_SECONDS: Duration = Duration::from_secs(10);

  /// A stand-in `adb` whose `keygen FILE` writes FILE and FILE.pub and counts
  /// its runs, so the test can tell a generation from a reuse.
  #[cfg(unix)]
  fn fake_adb(dir: &Path) -> PathBuf {
    let script = dir.join("adb");
    proc::test_stub::install(
      &script,
      &format!(
        "#!/bin/sh\n[ \"$1\" = keygen ] || exit 2\nprintf k > \"$2\"; printf p > \"$2.pub\"; echo run >> '{}'\n",
        dir.join("runs").display()
      ),
    );
    script
  }

  #[cfg(unix)]
  #[test]
  fn a_missing_host_key_is_generated_once_in_the_managed_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    let adb = fake_adb(dir.path());
    let key = dir.path().join("home/.android/adbkey");

    assert_eq!(ensure_host_key_at(&adb, &key).expect("generated"), key);
    assert!(key.is_file());
    assert!(dir.path().join("home/.android/adbkey.pub").is_file());

    // A second call must reuse the pair: a new key would de-authorise every
    // device that trusts the old one.
    ensure_host_key_at(&adb, &key).expect("reused");
    let runs = std::fs::read_to_string(dir.path().join("runs")).expect("runs");
    assert_eq!(runs.lines().count(), 1);
  }

  #[cfg(unix)]
  #[test]
  fn a_keygen_that_writes_nothing_is_an_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let key = dir.path().join(".android/adbkey");
    let error = ensure_host_key_at(Path::new("/usr/bin/true"), &key).expect_err("no key");
    assert!(error.contains("adbkey"), "{error}");
  }

  #[test]
  fn capture_keeps_both_streams_and_the_exit_code() {
    let captured = capture(
      shell(per_os(
        "echo out; echo err >&2; exit 3",
        "echo out& echo err 1>&2& exit 3",
      )),
      TEN_SECONDS,
    )
    .expect("ran");
    assert_eq!(captured.code, Some(3));
    assert_eq!(captured.stdout_text(), "out");
    assert_eq!(captured.stderr_text(), "err");
    assert!(!captured.success());
    assert!(!captured.truncated);
  }

  /// The whole reason this function exists. `proc::run` reads the pipe only
  /// after the child exits, so a child that writes past the 64 KiB pipe buffer
  /// can only ever end at the deadline. A `screencap` PNG is 1.4 MB.
  #[cfg(not(windows))]
  #[test]
  fn capture_survives_an_output_far_larger_than_a_pipe_buffer() {
    // 4 MiB of zeros: comfortably past every pipe buffer, and past the point
    // where `proc::run` would time out instead of returning.
    let captured = capture(
      shell("dd if=/dev/zero bs=65536 count=64 2>/dev/null"),
      TEN_SECONDS,
    )
    .expect("ran");
    assert_eq!(captured.code, Some(0));
    assert_eq!(captured.stdout.len(), 64 * 65536);
    assert!(!captured.truncated);
  }

  /// Raw bytes, not lossy text: `String::from_utf8_lossy` would turn every
  /// invalid sequence in a PNG into U+FFFD.
  #[cfg(not(windows))]
  #[test]
  fn capture_returns_bytes_that_are_not_valid_utf8_unchanged() {
    let captured = capture(shell("printf '\\211PNG\\r\\n\\032\\n'"), TEN_SECONDS).expect("ran");
    assert_eq!(
      captured.stdout,
      vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a],
      "the PNG signature must survive byte for byte"
    );
  }

  #[test]
  fn a_child_that_outlives_its_deadline_is_killed_promptly() {
    let started = std::time::Instant::now();
    let error = capture(
      shell(per_os("sleep 30", "ping -n 31 127.0.0.1 >nul")),
      Duration::from_millis(200),
    )
    .expect_err("times out");
    assert!(
      matches!(error, AdbError::Launch(RunError::TimedOut(_))),
      "{error:?}"
    );
    assert!(
      started.elapsed() < Duration::from_secs(5),
      "returned after {:?}",
      started.elapsed()
    );
  }

  /// A child writing forever must not wedge the reader threads: the kill
  /// closes the pipes, the readers see EOF, and the call returns.
  #[cfg(not(windows))]
  #[test]
  fn a_child_flooding_stdout_still_times_out_instead_of_hanging() {
    let started = std::time::Instant::now();
    let error = capture(
      shell("while true; do echo flooding-the-pipe; done"),
      Duration::from_millis(300),
    )
    .expect_err("times out");
    assert!(matches!(error, AdbError::Launch(RunError::TimedOut(_))));
    assert!(
      started.elapsed() < Duration::from_secs(10),
      "returned after {:?}",
      started.elapsed()
    );
  }

  #[test]
  fn a_missing_binary_is_an_error_not_a_hang() {
    let error =
      capture(hidden_command("emufleet-no-such-adb-xyz"), TEN_SECONDS).expect_err("no binary");
    assert!(matches!(error, AdbError::Launch(RunError::Spawn(_))));
  }

  #[test]
  fn require_turns_a_non_zero_exit_into_the_reason_adb_gave() {
    let captured = capture(
      shell(per_os("echo boom >&2; exit 1", "echo boom 1>&2& exit 1")),
      TEN_SECONDS,
    )
    .expect("ran");
    let error = captured.require("install").expect_err("non-zero");
    let message = error.to_string();
    assert!(message.contains("install"), "{message}");
    assert!(message.contains("boom"), "{message}");
  }

  #[test]
  fn require_passes_a_clean_run_through() {
    let captured = capture(shell("echo fine"), TEN_SECONDS).expect("ran");
    assert_eq!(
      captured.require("devices").expect("ok").stdout_text(),
      "fine"
    );
  }

  /// adb is inconsistent about which stream carries a failure — `install` uses
  /// stderr, `uninstall` and `root` use stdout — so parsers read both.
  #[test]
  fn combined_text_joins_whichever_streams_spoke() {
    let both = Captured {
      code: Some(1),
      stdout: b"first".to_vec(),
      stderr: b"second".to_vec(),
      truncated: false,
    };
    assert_eq!(both.combined_text(), "first\nsecond");
    let only_err = Captured {
      code: Some(1),
      stdout: Vec::new(),
      stderr: b"second".to_vec(),
      truncated: false,
    };
    assert_eq!(only_err.combined_text(), "second");
    let silent = Captured {
      code: Some(0),
      stdout: Vec::new(),
      stderr: Vec::new(),
      truncated: false,
    };
    assert_eq!(silent.combined_text(), "");
  }

  #[test]
  fn the_targeted_command_carries_the_serial_and_the_scan_override() {
    let adb = Adb::at(PathBuf::from("/opt/sdk/platform-tools/adb"));
    let serial = Serial::for_console_port(5554);
    let command = adb.targeted(&serial);
    let args: Vec<_> = command
      .get_args()
      .map(|a| a.to_string_lossy().into_owned())
      .collect();
    assert_eq!(args, vec!["-s", "emulator-5554"]);
    assert_eq!(command.get_program(), "/opt/sdk/platform-tools/adb");
    let envs: Vec<_> = command
      .get_envs()
      .map(|(k, v)| {
        (
          k.to_string_lossy().into_owned(),
          v.map(|v| v.to_string_lossy().into_owned()),
        )
      })
      .collect();
    assert!(
      envs.contains(&(
        port_pool::ADB_SCAN_MAX_ENV.to_string(),
        Some(port_pool::adb_scan_max_value().to_string())
      )),
      "the emulator scan range must be widened on every call: {envs:?}"
    );
  }

  #[test]
  fn a_bare_command_carries_no_serial() {
    let adb = Adb::at(PathBuf::from("adb"));
    assert_eq!(adb.command().get_args().count(), 0);
  }

  #[test]
  fn a_production_build_error_says_it_is_permanent() {
    let message = AdbError::ProductionBuild {
      serial: "emulator-5554".to_string(),
    }
    .to_string();
    assert!(message.contains("emulator-5554"), "{message}");
    assert!(message.contains("permanent"), "{message}");
    assert!(message.contains("Play Store"), "{message}");
  }

  #[test]
  fn errors_convert_to_the_string_a_command_returns() {
    let text: String = AdbError::NoSdk.into();
    assert!(text.contains("No Android SDK"), "{text}");
  }
}
