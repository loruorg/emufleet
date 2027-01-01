//! Every child process of EmuFleet starts here.
//!
//! - **No console window on Windows.** The app owns no console, so Windows
//!   would make one for a console program, and it flashes on the screen.
//! - **Deadlines.** Nothing waits without one. A child that is too slow is
//!   killed and reaped.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// `CREATE_NO_WINDOW` from the Win32 process-creation flags.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// How often a wait looks at the child again.
const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(20);

/// A `Command` with the environment of the user, and no console window. Use it
/// for every child process.
///
/// An AppImage puts its own libraries and settings in the environment. Those
/// are for EmuFleet only, so they are taken out again.
pub fn user_command(program: impl AsRef<OsStr>) -> Command {
  let mut command = Command::new(program);
  #[cfg(windows)]
  {
    use std::os::windows::process::CommandExt;
    command.creation_flags(CREATE_NO_WINDOW);
  }
  if let Some(bundle) = std::env::var_os("APPDIR").filter(|dir| !dir.is_empty()) {
    let bundle = PathBuf::from(bundle);
    for (name, value) in std::env::vars_os() {
      match outside_of(&bundle, &value) {
        Some(rest) if rest == value => {}
        Some(rest) => _ = command.env(&name, rest),
        None => _ = command.env_remove(&name),
      }
    }
  }
  command
}

/// `value` without the paths inside `bundle`. `None` when nothing is left.
fn outside_of(bundle: &Path, value: &OsStr) -> Option<OsString> {
  let is_inside = |path: &Path| path.starts_with(bundle);
  if !std::env::split_paths(value).any(|path| is_inside(&path)) {
    return Some(value.to_os_string());
  }
  let rest: Vec<PathBuf> = std::env::split_paths(value)
    .filter(|path| !is_inside(path) && !path.as_os_str().is_empty())
    .collect();
  if rest.is_empty() {
    return None;
  }
  std::env::join_paths(rest).ok()
}

/// Why a run produced no usable output.
#[derive(Debug)]
pub enum RunError {
  /// The program could not be started at all (missing binary, no permission).
  Spawn(io::Error),
  /// The deadline passed. The child was killed and reaped before returning.
  TimedOut(Duration),
  /// Waiting on the child failed.
  Wait(io::Error),
  /// The blocking worker was cancelled or panicked.
  Canceled,
}

impl fmt::Display for RunError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Spawn(e) => write!(f, "could not start process: {e}"),
      Self::TimedOut(after) => write!(f, "process timed out after {after:?}"),
      Self::Wait(e) => write!(f, "could not wait for process: {e}"),
      Self::Canceled => write!(f, "process wait was cancelled"),
    }
  }
}

/// Wait for `child` for at most `timeout`. `Ok(false)` means that it still
/// runs, and the caller decides what to do.
pub fn wait_until(child: &mut Child, timeout: Duration) -> io::Result<bool> {
  let deadline = Instant::now() + timeout;
  loop {
    if child.try_wait()?.is_some() {
      return Ok(true);
    }
    let now = Instant::now();
    if now >= deadline {
      return Ok(false);
    }
    std::thread::sleep(WAIT_POLL_INTERVAL.min(deadline - now));
  }
}

/// Kill a child and reap it, so no zombie stays for the life of the app.
pub fn kill_and_reap(child: &mut Child) {
  let _ = child.kill();
  let _ = child.wait();
}

/// The text that a program printed, when it ended well.
pub fn stdout_of(command: Command, timeout: Duration) -> Option<String> {
  let captured = capture(command, timeout).ok()?;
  captured.success().then(|| captured.stdout_text())
}

/// The most that is kept of a text. What comes after it is read and dropped,
/// so the child still ends instead of waiting on a full pipe.
const MAX_CAPTURE_BYTES: usize = 8 * 1024 * 1024;

/// What a finished run said on stdout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Captured {
  /// `None` when the child was killed by a signal.
  code: Option<i32>,
  stdout: Vec<u8>,
}

impl Captured {
  pub fn success(&self) -> bool {
    self.code == Some(0)
  }

  /// Trimmed, and with the same line ends on every system.
  pub fn stdout_text(&self) -> String {
    let text = String::from_utf8_lossy(&self.stdout);
    text.trim().replace("\r\n", "\n")
  }
}

/// Run a command to its end, with a deadline. The pipe is read while it runs,
/// because a child that fills it waits for the reader.
pub fn capture(mut command: Command, timeout: Duration) -> Result<Captured, RunError> {
  command
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
  let mut child = command.spawn().map_err(RunError::Spawn)?;
  let stdout = child.stdout.take();
  let reader = std::thread::spawn(move || drain(stdout));

  let exited = match wait_until(&mut child, timeout) {
    Ok(exited) => exited,
    Err(e) => {
      kill_and_reap(&mut child);
      return Err(RunError::Wait(e));
    }
  };
  if !exited {
    // A grandchild can hold the pipe open, so nobody waits for the reader.
    kill_and_reap(&mut child);
    return Err(RunError::TimedOut(timeout));
  }

  let code = child.wait().map_err(RunError::Wait)?.code();
  Ok(Captured {
    code,
    stdout: reader.join().unwrap_or_default(),
  })
}

/// [`capture`], away from the async threads. The deadline holds inside of it,
/// so a child that hangs is killed and not left behind.
pub async fn capture_async(command: Command, timeout: Duration) -> Result<Captured, RunError> {
  match tauri::async_runtime::spawn_blocking(move || capture(command, timeout)).await {
    Ok(result) => result,
    Err(_) => Err(RunError::Canceled),
  }
}

/// Read a pipe to its end and keep at most [`MAX_CAPTURE_BYTES`].
fn drain(pipe: Option<impl Read>) -> Vec<u8> {
  let Some(mut pipe) = pipe else {
    return Vec::new();
  };
  let mut kept = Vec::new();
  let mut chunk = [0u8; 16 * 1024];
  loop {
    match pipe.read(&mut chunk) {
      Ok(0) => break,
      Ok(n) => {
        let room = MAX_CAPTURE_BYTES.saturating_sub(kept.len());
        kept.extend_from_slice(&chunk[..room.min(n)]);
      }
      Err(ref e) if e.kind() == io::ErrorKind::Interrupted => {}
      Err(_) => break,
    }
  }
  kept
}

#[cfg(test)]
mod tests {
  use super::*;

  const TEN_SECONDS: Duration = Duration::from_secs(10);

  /// The same script for `sh` and for `cmd`.
  fn per_os<'a>(unix: &'a str, windows: &'a str) -> &'a str {
    if cfg!(windows) { windows } else { unix }
  }

  fn shell(script: &str) -> Command {
    let mut command = user_command(per_os("sh", "cmd"));
    command.args([per_os("-c", "/C"), script]);
    command
  }

  fn slow() -> Command {
    shell(per_os("sleep 30", "ping -n 31 127.0.0.1 >nul"))
  }

  #[test]
  fn the_text_and_the_exit_code_come_back() {
    let script = per_os("echo a; echo b; exit 3", "echo a& echo b& exit 3");
    let output = capture(shell(script), TEN_SECONDS).expect("run");
    assert_eq!(output.code, Some(3));
    assert!(!output.success());
    assert_eq!(output.stdout_text(), "a\nb");
  }

  #[test]
  fn the_text_of_a_failed_run_does_not_count() {
    assert_eq!(stdout_of(shell("exit 1"), TEN_SECONDS), None);
    assert_eq!(
      stdout_of(shell("echo ok"), TEN_SECONDS),
      Some("ok".to_string())
    );
  }

  #[test]
  fn a_missing_program_is_an_error_and_no_hang() {
    let error = capture(user_command("emufleet-no-such-binary-xyz"), TEN_SECONDS)
      .expect_err("missing binary");
    assert!(matches!(error, RunError::Spawn(_)));
  }

  #[test]
  fn a_slow_child_is_killed_at_the_deadline() {
    let started = Instant::now();
    let error = capture(slow(), Duration::from_millis(150)).expect_err("too slow");
    assert!(matches!(error, RunError::TimedOut(_)));
    assert!(
      started.elapsed() < Duration::from_secs(5),
      "returned after {:?}",
      started.elapsed()
    );
  }

  #[test]
  fn an_appimage_keeps_its_folders_to_itself() {
    let bundle = Path::new("/tmp/.mount_emu");
    let joined = std::env::join_paths(["/tmp/.mount_emu/usr/lib", "/usr/lib"]).expect("join");
    let rest = |value: &OsStr| outside_of(bundle, value);
    assert_eq!(rest(&joined), Some("/usr/lib".into()));
    assert_eq!(rest("/tmp/.mount_emu/usr/lib".as_ref()), None);
    assert_eq!(rest("plain".as_ref()), Some("plain".into()));
  }

  #[test]
  fn a_wait_says_if_the_child_still_runs() {
    let mut child = slow().stdout(Stdio::null()).spawn().expect("spawn");
    assert!(!wait_until(&mut child, Duration::from_millis(80)).expect("wait"));
    kill_and_reap(&mut child);
    assert!(child.wait().is_ok());
    let mut child = shell("exit 0").spawn().expect("spawn");
    assert!(wait_until(&mut child, TEN_SECONDS).expect("wait"));
  }
}
