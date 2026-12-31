//! Every child process EmuFleet spawns goes through this module.
//!
//! Two problems are solved here, and neither is optional.
//!
//! **No console windows on Windows.** `main.rs` sets
//! `windows_subsystem = "windows"`, so the process owns no console. A plain
//! `Command::spawn` of a console program then makes Windows *allocate* one,
//! which flashes on screen for as long as the child runs. The device watcher
//! runs an `adb` probe each second for every booting device, so that is dozens
//! of black windows a minute. `CREATE_NO_WINDOW` suppresses the allocation.
//!
//! **Deadlines.** `adb` blocks forever when its server is wedged or a
//! transport is half-open, and the old code called `.output()` with no bound at
//! all. Nothing here waits without a deadline, and nothing is left unreaped:
//! a timed-out child is killed *and* waited on, so no zombie survives the call.
//!
//! **Isolation.** Every child gets the [`ManagedEnv`]: the managed SDK, the
//! managed AVD directory and a managed Android user directory, with every
//! inherited variable that could point at Android Studio, a system SDK, a JDK
//! or another adb server removed. It is applied here, in [`hidden_command`],
//! because that is the one constructor every spawn site already uses; a child
//! that skipped it would read `~/.android` and the user's shell environment.

use crate::paths;
use crate::runtime::{adb_server, port_pool};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// `CREATE_NO_WINDOW` from the Win32 process-creation flags. Hard-coded rather
/// than pulled from `windows-sys` so this module needs no extra dependency;
/// the value is fixed ABI and has never changed.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// How often a wait loop re-checks a child. Short enough that a fast `adb`
/// call is not noticeably delayed, long enough not to spin a core.
const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(20);

/// A `Command` that will never make Windows allocate a console window, and
/// that carries the [`ManagedEnv`].
///
/// Use this instead of `std::process::Command::new` for *every* spawn.
#[cfg(windows)]
pub fn hidden_command(program: impl AsRef<OsStr>) -> Command {
  use std::os::windows::process::CommandExt;
  let mut command = Command::new(program);
  command.creation_flags(CREATE_NO_WINDOW);
  ManagedEnv::current().apply(&mut command);
  command
}

/// A `Command` carrying the [`ManagedEnv`]. Nothing to suppress off Windows,
/// where a child inherits the parent's (absent) terminal instead of being given
/// a new one.
#[cfg(not(windows))]
pub fn hidden_command(program: impl AsRef<OsStr>) -> Command {
  let mut command = Command::new(program);
  ManagedEnv::current().apply(&mut command);
  command
}

/// A `Command` with the environment of the user, and no console window.
///
/// For a program that acts for the user: it opens links in their browser and
/// reads their theme and fonts, all of which hang on the real `HOME`. The
/// tools of the SDK use [`hidden_command`].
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

/// Inherited variables that would point a child at another Android or Java
/// install, or at an adb server this app did not start. Removed from every
/// child.
///
/// - `ANDROID_SDK_HOME` and `ANDROID_PREFS_ROOT` move the emulator's user
///   directory (both strings are in this SDK's `libandroid-emu-shared`).
/// - `ADB_SERVER_SOCKET` and `ANDROID_ADB_SERVER_ADDRESS` move the adb
///   server. The emulator honours only the port when it registers itself, so
///   either could leave adb talking to a server the emulator never announced
///   itself to. `ANDROID_ADB_SERVER_PORT` is not removed: [`ManagedEnv`] sets
///   it to EmuFleet's own server port.
/// - `ANDROID_SERIAL` would silently retarget a bare `adb` call.
/// - The JDK variables are dropped because nothing here runs Java, and
///   `JAVA_HOME` commonly names Android Studio's bundled JBR.
pub const FOREIGN_ENV: &[&str] = &[
  "ANDROID_SDK_HOME",
  "ANDROID_PREFS_ROOT",
  "ANDROID_NDK_HOME",
  "ANDROID_NDK_ROOT",
  "ANDROID_PRODUCT_OUT",
  "ANDROID_SERIAL",
  "ADB_SERVER_SOCKET",
  "ANDROID_ADB_SERVER_ADDRESS",
  "JAVA_HOME",
  "JDK_HOME",
  "STUDIO_JDK",
  "STUDIO_GRADLE_JDK",
];

/// The variable that names the adb server port.
pub const ADB_SERVER_PORT_ENV: &str = "ANDROID_ADB_SERVER_PORT";
/// `0` turns off the adb server's mDNS discovery (in the strings of adb 37).
pub const ADB_MDNS_ENV: &str = "ADB_MDNS";
/// `1` compresses the RAM file of a snapshot (in the strings of emulator 37).
pub const SNAPSHOT_COMPRESS_ENV: &str = "ANDROID_SNAPSHOT_COMPRESS";

/// The managed locations every child process is pointed at.
///
/// What each tool actually honours, read from the shipped binaries rather than
/// assumed:
///
/// - `adb` 37.0.0 keeps its key at `$HOME/.android/adbkey` and reads no
///   `ANDROID_*` home variable at all (its string table has `HOME`,
///   `ADB_VENDOR_KEYS` and the server variables, nothing else). So on Unix
///   `HOME` is the managed [`paths::tool_home_dir`]; that is the only way to
///   keep adb out of `~/.android`.
/// - The emulator 36.6 reads `ANDROID_EMULATOR_HOME`, `ANDROID_AVD_HOME`,
///   `ANDROID_SDK_ROOT`/`ANDROID_HOME`, and injects the `adbkey.pub` from its
///   user directory into the guest. Pointing that directory at the same
///   `.android` adb uses is what keeps a booted device authorised.
/// - `ANDROID_USER_HOME` is the current name newer tools read; set to the same
///   directory so they agree.
/// - `ADB_VENDOR_KEYS` names the managed key explicitly. On Windows adb takes
///   its home from the shell profile API, not from `HOME`, so this is how a
///   server started there still offers the key the emulator injected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedEnv {
  pub sdk_root: PathBuf,
  pub avd_home: PathBuf,
  /// `HOME` for tools on Unix.
  pub tool_home: PathBuf,
  /// `<tool_home>/.android`.
  pub user_home: PathBuf,
}

impl ManagedEnv {
  /// The managed layout of this session, created on first use.
  pub fn current() -> &'static ManagedEnv {
    static CURRENT: OnceLock<ManagedEnv> = OnceLock::new();
    CURRENT.get_or_init(|| ManagedEnv {
      sdk_root: paths::sdk_dir(),
      avd_home: paths::devices_dir(),
      tool_home: paths::tool_home_dir(),
      user_home: paths::android_user_home(),
    })
  }

  /// adb's private key in the managed user directory.
  pub fn adb_key(&self) -> PathBuf {
    self.user_home.join("adbkey")
  }

  /// Every change this environment makes: `Some` sets a variable, `None`
  /// removes an inherited one. Pure, so the policy is testable without a
  /// spawn.
  pub fn vars(&self) -> Vec<(&'static str, Option<OsString>)> {
    let mut vars: Vec<(&'static str, Option<OsString>)> =
      FOREIGN_ENV.iter().map(|name| (*name, None)).collect();
    let sdk = self.sdk_root.clone().into_os_string();
    vars.push(("ANDROID_SDK_ROOT", Some(sdk.clone())));
    vars.push(("ANDROID_HOME", Some(sdk)));
    vars.push((
      "ANDROID_AVD_HOME",
      Some(self.avd_home.clone().into_os_string()),
    ));
    let user_home = self.user_home.clone().into_os_string();
    vars.push(("ANDROID_USER_HOME", Some(user_home.clone())));
    vars.push(("ANDROID_EMULATOR_HOME", Some(user_home)));
    vars.push(("ADB_VENDOR_KEYS", Some(self.adb_key().into_os_string())));
    // Read by the adb *server* when it starts: a stock server scans only
    // 5554..=5584 for emulators, and the port pool hands out up to 5682.
    vars.push((
      port_pool::ADB_SCAN_MAX_ENV,
      Some(OsString::from(port_pool::adb_scan_max_value().to_string())),
    ));
    // adb and the emulator both read this: adb to find its server, the
    // emulator to register with it. See `runtime::adb_server`.
    vars.push((
      ADB_SERVER_PORT_ENV,
      Some(OsString::from(adb_server::SERVER_PORT.to_string())),
    ));
    // The server otherwise listens for mDNS on UDP 0.0.0.0:5353, to find
    // phones on Wi-Fi. This server serves only emulators, and the listener
    // made Windows Firewall ask about adb.exe on the first start.
    vars.push((ADB_MDNS_ENV, Some(OsString::from("0"))));
    // Without this the emulator writes gigabytes of RAM from its main loop. On
    // a slow or busy disk its own watchdog takes that for a hang and ends the
    // emulator in the middle of the save. Compressed, the main loop goes on.
    vars.push((SNAPSHOT_COMPRESS_ENV, Some(OsString::from("1"))));
    if cfg!(unix) {
      vars.push(("HOME", Some(self.tool_home.clone().into_os_string())));
    }
    vars
  }

  /// Apply [`vars`](Self::vars) to a command. A caller's own later `env` call
  /// still wins, so a per-call `ANDROID_SERIAL` keeps working.
  pub fn apply(&self, command: &mut Command) {
    for (name, value) in self.vars() {
      match value {
        Some(value) => command.env(name, value),
        None => command.env_remove(name),
      };
    }
  }
}

/// What a finished run produced. `stdout` is lossy-decoded and trimmed, which
/// is what every caller here wants: `adb` answers are single short tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
  pub success: bool,
  pub stdout: String,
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

/// Wait for `child` for at most `timeout`.
///
/// `Ok(true)` means it exited on its own; `Ok(false)` means the deadline
/// passed and the child is still running (the caller decides what to do).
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
    // Never overshoot the deadline by a whole poll interval.
    std::thread::sleep(WAIT_POLL_INTERVAL.min(deadline - now));
  }
}

/// Kill a child and *reap* it. The `wait` is the point: without it every
/// start/stop cycle leaves a zombie PID behind for the lifetime of the app.
pub fn kill_and_reap(child: &mut Child) {
  let _ = child.kill();
  let _ = child.wait();
}

/// Run `command` to completion, capturing stdout, with a hard deadline.
///
/// stdin is `/dev/null`, so a child can never block on input. Both pipes are
/// drained concurrently with the wait by [`capture`], so a child that writes
/// more than one pipe buffer cannot deadlock; this used to read the pipes only
/// after the child exited, which turned any large output into a timeout.
pub fn run(command: Command, timeout: Duration) -> Result<Output, RunError> {
  let captured = capture(command, timeout)?;
  Ok(Output {
    success: captured.success(),
    stdout: captured.stdout_text(),
  })
}

/// Everything a finished run produced: both streams and the raw exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FullOutput {
  /// `None` when the child was killed by a signal.
  pub code: Option<i32>,
  pub stdout: String,
  pub stderr: String,
}

impl FullOutput {
  /// stdout, or stderr when stdout said nothing. `emulator -help-gpu` prints
  /// to either depending on the build.
  pub fn text(&self) -> &str {
    if self.stdout.trim().is_empty() {
      &self.stderr
    } else {
      &self.stdout
    }
  }
}

/// [`run`] for callers that need stderr, or the exit code itself.
///
/// The host preflight needs both: `emulator-check` exits non-zero on a
/// perfectly successful run (`cpu-info` alone exits 128), and
/// `emulator -help-gpu` prints its mode list to stderr on some builds. Neither
/// fits `run`'s success/stdout pair, and both used to call `.output()` instead
/// — the one thing this module exists to stop, because `.output()` waits with
/// no bound at all and those probes run on the thread that dispatches IPC.
///
/// Both pipes are drained concurrently with the wait by [`capture`]. This used
/// to read them only after the child exited, so a child writing past one pipe
/// buffer (64 KiB on Unix) hit the deadline instead of finishing — harmless for
/// the sub-kilobyte probes here, fatal for the callers that have since arrived,
/// which is why there is now one implementation rather than two.
pub fn run_capturing(command: Command, timeout: Duration) -> Result<FullOutput, RunError> {
  let captured = capture(command, timeout)?;
  Ok(FullOutput {
    code: captured.code,
    stdout: String::from_utf8_lossy(&captured.stdout).into_owned(),
    stderr: String::from_utf8_lossy(&captured.stderr).into_owned(),
  })
}

/// [`run`], moved off the caller's thread.
///
/// Tauri's async runtime is tokio, so a `#[tauri::command] async fn` body runs
/// on it; blocking there would stall every other command. This hands the wait
/// to the blocking pool instead. The deadline is enforced *inside* the worker,
/// so a hung child is killed rather than merely abandoned — which is what a
/// `tokio::time::timeout` wrapped around an uncancellable blocking call would
/// have done.
pub async fn run_async(command: Command, timeout: Duration) -> Result<Output, RunError> {
  match tauri::async_runtime::spawn_blocking(move || run(command, timeout)).await {
    Ok(result) => result,
    Err(_) => Err(RunError::Canceled),
  }
}

/// Run a command and return trimmed stdout only when it exited successfully.
/// Errors and non-zero exits collapse to `None`, which is what the boot probes
/// want: "the emulator did not answer" and "the emulator answered no" are the
/// same thing to them.
pub fn stdout_of(command: Command, timeout: Duration) -> Option<String> {
  match run(command, timeout) {
    Ok(output) if output.success => Some(output.stdout),
    _ => None,
  }
}

/// Async twin of [`stdout_of`].
pub async fn stdout_of_async(command: Command, timeout: Duration) -> Option<String> {
  match run_async(command, timeout).await {
    Ok(output) if output.success => Some(output.stdout),
    _ => None,
  }
}

/// Per-stream capture ceiling for [`capture`]. A `screencap` PNG is ~1.4 MB and
/// a `dumpsys package` dump is ~200 KB, so 64 MiB is far past anything this app
/// asks for while still refusing to buffer a `bugreport` or a runaway `logcat`
/// into RAM. Past the ceiling the reader keeps draining and discarding, so the
/// child still finishes instead of blocking on a full pipe.
pub const MAX_CAPTURE_BYTES: usize = 64 * 1024 * 1024;

/// Program output as text. adb on Windows writes `adb shell` output with
/// `\r\n` line ends, so the same command answered differently on each OS.
fn text(bytes: &[u8]) -> String {
  String::from_utf8_lossy(bytes).trim().replace("\r\n", "\n")
}

/// Both streams of a finished run, as raw bytes.
///
/// Bytes rather than `String`, because `exec-out screencap -p` is a PNG and
/// `String::from_utf8_lossy` would replace every invalid sequence in it with
/// U+FFFD — silently corrupting every screenshot the app ever takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Captured {
  /// `None` when the child was killed by a signal.
  pub code: Option<i32>,
  pub stdout: Vec<u8>,
  pub stderr: Vec<u8>,
  /// True when either stream hit [`MAX_CAPTURE_BYTES`] and the rest was drained
  /// and discarded. Never silently: a caller that cares can refuse the result.
  pub truncated: bool,
}

impl Captured {
  /// True when the child exited zero.
  pub fn success(&self) -> bool {
    self.code == Some(0)
  }

  /// stdout as lossy text, trimmed, with `\n` line ends.
  pub fn stdout_text(&self) -> String {
    text(&self.stdout)
  }

  /// stderr as lossy text, trimmed, with `\n` line ends.
  pub fn stderr_text(&self) -> String {
    text(&self.stderr)
  }

  /// Both streams, in that order.
  ///
  /// `adb` is inconsistent about which one it uses — `install` prints its
  /// failure to stderr but `uninstall` prints it to stdout, and `root` prints
  /// its refusal to stdout — so every parser here reads the pair.
  pub fn combined_text(&self) -> String {
    let stdout = self.stdout_text();
    let stderr = self.stderr_text();
    match (stdout.is_empty(), stderr.is_empty()) {
      (true, _) => stderr,
      (_, true) => stdout,
      _ => format!("{stdout}\n{stderr}"),
    }
  }
}

/// Run a command to completion with a deadline, draining **both** pipes while
/// the wait runs.
///
/// **This is the module's one way to run a child**, and the reason it drains
/// concurrently is a real failure mode rather than a precaution. [`run`] and
/// [`run_capturing`] used to wait for the child first and read the pipes
/// afterwards, so a child writing more than one pipe buffer (64 KiB on Unix)
/// without exiting hit the deadline instead of finishing. That is fine for a
/// one-line answer and fatal for the calls this crate actually makes:
/// `screencap` is 1.4 MB, `dumpsys package` is ~200 KB, `getprop` is ~60 KB and
/// `aapt2 dump badging` on a heavily-localised APK is well past the bound. Both
/// of those now build on this.
///
/// The command must come from [`hidden_command`], so Windows never allocates a
/// console; the deadline is [`wait_until`]; and a child that outlives it is
/// [`kill_and_reap`]ed rather than abandoned.
pub fn capture(mut command: Command, timeout: Duration) -> Result<Captured, RunError> {
  command
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
  let mut child = command.spawn().map_err(RunError::Spawn)?;

  // Taken before the wait: the reader threads must be draining while the child
  // is still running, which is the entire point of this function.
  let stdout = child.stdout.take();
  let stderr = child.stderr.take();
  let out_reader = std::thread::spawn(move || drain(stdout));
  let err_reader = std::thread::spawn(move || drain(stderr));

  let exited = match wait_until(&mut child, timeout) {
    Ok(exited) => exited,
    Err(e) => {
      kill_and_reap(&mut child);
      join_readers(out_reader, err_reader);
      return Err(RunError::Wait(e));
    }
  };
  if !exited {
    // Killing the child closes its ends of the pipes. A grandchild that
    // inherited them can keep them open, so the readers get a short grace.
    kill_and_reap(&mut child);
    join_readers(out_reader, err_reader);
    return Err(RunError::TimedOut(timeout));
  }

  let code = child.wait().map_err(RunError::Wait)?.code();
  let (stdout, out_truncated) = out_reader.join().unwrap_or_default();
  let (stderr, err_truncated) = err_reader.join().unwrap_or_default();
  Ok(Captured {
    code,
    stdout,
    stderr,
    truncated: out_truncated || err_truncated,
  })
}

/// [`capture`], moved off the caller's thread.
///
/// Every Tauri command in this crate is an `async fn` running on tokio, so a
/// blocking wait there would stall every other command. The deadline is
/// enforced *inside* the worker, so a hung child is killed rather than merely
/// abandoned by a `tokio::time::timeout` wrapped round an uncancellable call.
pub async fn capture_async(command: Command, timeout: Duration) -> Result<Captured, RunError> {
  match tauri::async_runtime::spawn_blocking(move || capture(command, timeout)).await {
    Ok(result) => result,
    Err(_) => Err(RunError::Canceled),
  }
}

/// How long the pipe readers get after a kill. A grandchild that inherited
/// the pipes (`sh -c` on a shell that forks, or a tool that spawns a helper)
/// holds them open until it exits; past this the readers are left to finish
/// on their own instead of holding the caller.
const READER_GRACE: Duration = Duration::from_secs(1);

fn join_readers(
  out: std::thread::JoinHandle<(Vec<u8>, bool)>,
  err: std::thread::JoinHandle<(Vec<u8>, bool)>,
) {
  let deadline = Instant::now() + READER_GRACE;
  while !(out.is_finished() && err.is_finished()) && Instant::now() < deadline {
    std::thread::sleep(WAIT_POLL_INTERVAL);
  }
  // A handle that is dropped unjoined detaches its thread.
  if out.is_finished() {
    let _ = out.join();
  }
  if err.is_finished() {
    let _ = err.join();
  }
}

/// Read a pipe to EOF, keeping at most [`MAX_CAPTURE_BYTES`] and discarding the
/// rest.
///
/// Discarding rather than stopping is deliberate: a reader that simply stops
/// leaves the child blocked on a full pipe forever, which turns a large output
/// into a deadline instead of a truncated answer.
fn drain(pipe: Option<impl Read>) -> (Vec<u8>, bool) {
  let Some(mut pipe) = pipe else {
    return (Vec::new(), false);
  };
  let mut kept = Vec::new();
  let mut chunk = [0u8; 16 * 1024];
  let mut truncated = false;
  loop {
    match pipe.read(&mut chunk) {
      Ok(0) => break,
      Ok(n) => {
        let room = MAX_CAPTURE_BYTES.saturating_sub(kept.len());
        if room == 0 {
          truncated = true;
          continue;
        }
        let take = room.min(n);
        kept.extend_from_slice(&chunk[..take]);
        truncated |= take < n;
      }
      Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => {}
      Err(_) => break,
    }
  }
  (kept, truncated)
}

/// Stand-in executables for tests, without the first-launch stall.
///
/// macOS assesses every *new* executable file the first time it is launched.
/// Measured on the development Mac under a normal multi-agent build load: a
/// freshly written two-line `#!/bin/sh` script took 68 s and 43 s to start, and
/// 5 ms the second time. Every test that wrote a stub and gave it a 10 to 40 s
/// deadline therefore failed whenever the machine was busy (seven of them in
/// one run), and passed on a quiet rerun.
///
/// [`install`](test_stub::install) makes the stub path a symlink to one shared
/// trampoline, which runs the stub's script with `/bin/sh` as data. The
/// trampoline lives at a stable path in the temporary directory, so it is
/// assessed once per machine, and [`trampoline`](test_stub::trampoline) launches
/// it once per test process with no deadline before any test relies on it.
/// Inside the script `$0` is still the stub's own path and `"$@"` its
/// arguments, exactly as for a real executable.
#[cfg(all(test, unix))]
pub(crate) mod test_stub {
  use std::path::{Path, PathBuf};
  use std::sync::OnceLock;

  /// The body is passed as a `-c` script rather than sourced, so `$0` stays
  /// the stub's own path and a body that is one command (`sleep 30`) is
  /// exec'd in place by the shell. A sourced `sleep` was a grandchild that
  /// survived the deadline kill and held the output pipes open for 30 s.
  const TRAMPOLINE: &str = "#!/bin/sh\nexec /bin/sh -c \"$(cat \"$0.body\")\" \"$0\" \"$@\"\n";

  /// Write `contents` to `path` atomically, so concurrent test processes never
  /// launch a half-written file.
  fn publish(path: &Path, contents: &str, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    if std::fs::read_to_string(path).is_ok_and(|current| current == contents) {
      return;
    }
    let mut staging = path.as_os_str().to_owned();
    staging.push(format!(".staging-{}", std::process::id()));
    let staging = PathBuf::from(staging);
    std::fs::write(&staging, contents).expect("write trampoline");
    std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(mode)).expect("chmod");
    std::fs::rename(&staging, path).expect("publish trampoline");
  }

  /// The shared trampoline, assessed and launched once.
  pub(crate) fn trampoline() -> &'static Path {
    static TRAMPOLINE_PATH: OnceLock<PathBuf> = OnceLock::new();
    TRAMPOLINE_PATH.get_or_init(|| {
      let path = std::env::temp_dir().join("emufleet-test-trampoline-v2");
      publish(&path, TRAMPOLINE, 0o755);
      publish(&body_path(&path), "exit 0\n", 0o644);
      // The one launch that may be slow. No deadline: a stall here is the OS,
      // not the code under test.
      let status = std::process::Command::new(&path)
        .status()
        .expect("launch the test trampoline");
      assert!(status.success(), "the test trampoline does not run");
      path
    })
  }

  fn body_path(stub: &Path) -> PathBuf {
    let mut body = stub.as_os_str().to_owned();
    body.push(".body");
    PathBuf::from(body)
  }

  /// Make `path` an executable that runs `script` (a `#!/bin/sh` script; the
  /// shebang line is optional).
  pub(crate) fn install(path: &Path, script: &str) {
    let trampoline = trampoline();
    std::fs::write(body_path(path), script).expect("write stub body");
    let _ = std::fs::remove_file(path);
    std::os::unix::fs::symlink(trampoline, path).expect("link stub");
  }
}

#[cfg(test)]
mod tests {
  use super::{
    ManagedEnv, Output, RunError, hidden_command, kill_and_reap, run, stdout_of, wait_until,
  };
  use std::path::PathBuf;
  use std::time::Duration;

  /// A shell that exists on every platform we ship to, plus the flag that runs
  /// one command string.
  /// The same script for `sh` and for `cmd`.
  fn per_os<'a>(unix: &'a str, windows: &'a str) -> &'a str {
    if cfg!(windows) { windows } else { unix }
  }

  fn shell(script: &str) -> std::process::Command {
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

  #[test]
  fn hidden_command_keeps_the_program_it_was_given() {
    let command = hidden_command("adb");
    assert_eq!(command.get_program(), "adb");
  }

  fn env_of(command: &std::process::Command) -> Vec<(String, Option<String>)> {
    command
      .get_envs()
      .map(|(k, v)| {
        (
          k.to_string_lossy().into_owned(),
          v.map(|v| v.to_string_lossy().into_owned()),
        )
      })
      .collect()
  }

  fn layout() -> ManagedEnv {
    ManagedEnv {
      sdk_root: PathBuf::from("/data/emufleet/sdk"),
      avd_home: PathBuf::from("/data/emufleet/devices"),
      tool_home: PathBuf::from("/data/emufleet/home"),
      user_home: PathBuf::from("/data/emufleet/home/.android"),
    }
  }

  #[test]
  fn every_android_location_points_into_the_managed_root() {
    let env = layout();
    let vars = env.vars();
    let value = |name: &str| {
      vars
        .iter()
        .find(|(key, _)| *key == name)
        .and_then(|(_, v)| v.clone())
        .map(|v| v.to_string_lossy().into_owned())
    };
    assert_eq!(
      value("ANDROID_SDK_ROOT").as_deref(),
      Some("/data/emufleet/sdk")
    );
    assert_eq!(value("ANDROID_HOME").as_deref(), Some("/data/emufleet/sdk"));
    assert_eq!(
      value("ANDROID_AVD_HOME").as_deref(),
      Some("/data/emufleet/devices")
    );
    assert_eq!(
      value("ANDROID_USER_HOME").as_deref(),
      Some("/data/emufleet/home/.android")
    );
    assert_eq!(
      value("ANDROID_EMULATOR_HOME").as_deref(),
      Some("/data/emufleet/home/.android")
    );
    let key = PathBuf::from("/data/emufleet/home/.android").join("adbkey");
    assert_eq!(value("ADB_VENDOR_KEYS").as_deref(), key.to_str());
    if cfg!(unix) {
      assert_eq!(value("HOME").as_deref(), Some("/data/emufleet/home"));
    } else {
      assert!(vars.iter().all(|(key, _)| *key != "HOME"));
    }
    for (name, value) in &vars {
      let Some(value) = value else { continue };
      if [
        crate::runtime::port_pool::ADB_SCAN_MAX_ENV,
        super::ADB_SERVER_PORT_ENV,
        super::ADB_MDNS_ENV,
        super::SNAPSHOT_COMPRESS_ENV,
      ]
      .contains(name)
      {
        continue;
      }
      assert!(
        value.to_string_lossy().starts_with("/data/emufleet"),
        "{name}={value:?} leaves the managed root"
      );
    }
  }

  #[test]
  fn foreign_android_and_java_variables_are_removed() {
    let vars = layout().vars();
    for name in [
      "JAVA_HOME",
      "ANDROID_SDK_HOME",
      "ANDROID_PREFS_ROOT",
      "ANDROID_SERIAL",
      "ADB_SERVER_SOCKET",
      "ANDROID_ADB_SERVER_ADDRESS",
    ] {
      assert!(
        vars.contains(&(name, None)),
        "{name} must be removed from every child"
      );
    }
  }

  /// A snapshot on a slow disk ends the emulator without this.
  #[test]
  fn snapshots_are_compressed() {
    assert!(layout().vars().contains(&(
      super::SNAPSHOT_COMPRESS_ENV,
      Some(std::ffi::OsString::from("1"))
    )));
  }

  /// adb and the emulator must agree on EmuFleet's own server, never the
  /// shared one on 5037.
  #[test]
  fn every_child_uses_the_private_adb_server() {
    let vars = layout().vars();
    let port: Vec<_> = vars
      .iter()
      .filter(|(name, _)| *name == super::ADB_SERVER_PORT_ENV)
      .collect();
    assert_eq!(port.len(), 1, "set once, never removed");
    assert_eq!(
      port[0].1.as_deref(),
      Some(std::ffi::OsStr::new(
        &crate::runtime::adb_server::SERVER_PORT.to_string()
      ))
    );
  }

  #[test]
  fn text_has_the_same_line_ends_on_every_os() {
    assert_eq!(super::text(b"16\r\n  top\r\n"), "16\n  top");
    assert_eq!(super::text(b" a\nb "), "a\nb");
  }

  /// The adb server listens on loopback only: no mDNS on 0.0.0.0, which
  /// made Windows Firewall ask about adb.exe.
  #[test]
  fn the_adb_server_does_not_listen_for_mdns() {
    let vars = layout().vars();
    assert!(vars.contains(&(super::ADB_MDNS_ENV, Some(std::ffi::OsString::from("0")))));
  }

  #[test]
  fn hidden_command_carries_the_managed_environment() {
    let command = hidden_command("adb");
    let envs = env_of(&command);
    let managed = ManagedEnv::current();
    assert!(envs.contains(&(
      "ANDROID_SDK_ROOT".to_string(),
      Some(managed.sdk_root.to_string_lossy().into_owned())
    )));
    assert!(envs.contains(&("JAVA_HOME".to_string(), None)));
    assert!(managed.sdk_root.starts_with(std::env::temp_dir()));
  }

  #[test]
  fn a_callers_own_variable_still_wins() {
    let mut command = hidden_command("adb");
    command.env("ANDROID_SERIAL", "emulator-5554");
    assert!(env_of(&command).contains(&(
      "ANDROID_SERIAL".to_string(),
      Some("emulator-5554".to_string())
    )));
  }

  #[cfg(unix)]
  #[test]
  fn a_stub_sees_its_own_name_and_arguments_and_sets_the_exit_code() {
    let dir = tempfile::tempdir().expect("tempdir");
    let stub = dir.path().join("Android Sdk/e2fsck");
    std::fs::create_dir_all(stub.parent().expect("parent")).expect("mkdir");
    super::test_stub::install(
      &stub,
      "#!/bin/sh\necho \"$(basename \"$0\") $*\"\necho err >&2\nexit 8\n",
    );
    let mut command = hidden_command(&stub);
    command.args(["-f", "a b"]);
    let started = std::time::Instant::now();
    let captured = super::capture(command, Duration::from_secs(10)).expect("ran");
    assert_eq!(captured.code, Some(8));
    assert_eq!(captured.stdout_text(), "e2fsck -f a b");
    assert_eq!(captured.stderr_text(), "err");
    assert!(
      started.elapsed() < Duration::from_secs(5),
      "a stub must start without the first-launch stall: {:?}",
      started.elapsed()
    );
  }

  /// The real effect, through a real child: the variable the parent has is
  /// gone, and the managed one is what the child sees.
  #[cfg(unix)]
  #[test]
  fn a_child_sees_the_managed_values_and_not_the_inherited_ones() {
    let mut command = hidden_command("sh");
    command
      .arg("-c")
      .arg("printf '%s|%s|%s' \"${JAVA_HOME-unset}\" \"$ANDROID_AVD_HOME\" \"$HOME\"");
    // Stands in for an inherited value without mutating this process's
    // environment, which other tests read concurrently.
    command.env("JAVA_HOME", "/Applications/Android Studio.app/Contents/jbr");
    ManagedEnv::current().apply(&mut command);
    let output = run(command, Duration::from_secs(10)).expect("run");
    let managed = ManagedEnv::current();
    assert_eq!(
      output.stdout,
      format!(
        "unset|{}|{}",
        managed.avd_home.display(),
        managed.tool_home.display()
      )
    );
  }

  #[test]
  fn run_captures_trimmed_stdout() {
    let output = run(shell("echo hello"), Duration::from_secs(10)).expect("run ok");
    assert_eq!(
      output,
      Output {
        success: true,
        stdout: "hello".to_string(),
      }
    );
  }

  #[test]
  fn run_reports_a_failing_exit_status() {
    let output = run(shell("exit 3"), Duration::from_secs(10)).expect("run ok");
    assert!(!output.success);
  }

  #[test]
  fn stdout_of_discards_a_failed_run() {
    assert_eq!(stdout_of(shell("exit 1"), Duration::from_secs(10)), None);
    assert_eq!(
      stdout_of(shell("echo ok"), Duration::from_secs(10)),
      Some("ok".to_string())
    );
  }

  #[test]
  fn spawning_a_missing_program_is_an_error_not_a_hang() {
    let error = run(
      hidden_command("emufleet-no-such-binary-xyz"),
      Duration::from_secs(5),
    )
    .expect_err("missing binary");
    assert!(matches!(error, RunError::Spawn(_)));
  }

  #[test]
  fn a_slow_child_is_killed_at_the_deadline() {
    let started = std::time::Instant::now();
    let error = run(
      shell(per_os("sleep 30", "ping -n 31 127.0.0.1 >nul")),
      Duration::from_millis(150),
    )
    .expect_err("should time out");
    assert!(matches!(error, RunError::TimedOut(_)));
    // The whole point: we return promptly instead of blocking for 30 seconds.
    assert!(
      started.elapsed() < Duration::from_secs(5),
      "returned after {:?}",
      started.elapsed()
    );
  }

  #[test]
  fn run_capturing_keeps_stderr_and_the_raw_exit_code() {
    let output = super::run_capturing(
      shell(per_os(
        "echo out; echo err >&2; exit 128",
        "echo out& echo err 1>&2& exit 128",
      )),
      TEN_SECONDS,
    )
    .expect("run ok");
    assert_eq!(
      output.code,
      Some(128),
      "a non-zero exit is data, not failure"
    );
    assert_eq!(output.stdout.trim(), "out");
    assert_eq!(output.stderr.trim(), "err");
    assert_eq!(output.text().trim(), "out");
  }

  #[test]
  fn run_capturing_falls_back_to_stderr_when_stdout_is_empty() {
    let output = super::run_capturing(shell("echo only-stderr >&2"), TEN_SECONDS).expect("run ok");
    assert_eq!(output.text().trim(), "only-stderr");
  }

  /// The whole reason this exists: the host probes used `.output()`, which
  /// waits forever.
  #[test]
  fn run_capturing_kills_a_child_that_outlives_its_deadline() {
    let started = std::time::Instant::now();
    let error = super::run_capturing(
      shell(per_os("sleep 30", "ping -n 31 127.0.0.1 >nul")),
      Duration::from_millis(150),
    )
    .expect_err("times out");
    assert!(matches!(error, RunError::TimedOut(_)));
    assert!(
      started.elapsed() < Duration::from_secs(5),
      "returned after {:?}",
      started.elapsed()
    );
  }

  const TEN_SECONDS: Duration = Duration::from_secs(10);

  #[test]
  fn wait_until_reports_an_exited_child() {
    let mut child = shell("exit 0")
      .stdout(std::process::Stdio::null())
      .spawn()
      .expect("spawn");
    assert!(wait_until(&mut child, Duration::from_secs(10)).expect("wait ok"));
  }

  #[test]
  fn wait_until_reports_a_still_running_child_then_reaps_it() {
    let mut child = shell(per_os("sleep 30", "ping -n 31 127.0.0.1 >nul"))
      .stdout(std::process::Stdio::null())
      .spawn()
      .expect("spawn");
    assert!(!wait_until(&mut child, Duration::from_millis(80)).expect("wait ok"));
    kill_and_reap(&mut child);
    // Reaped: the status is cached, so a second wait returns immediately.
    assert!(child.wait().is_ok());
  }

  #[tokio::test]
  async fn run_async_returns_the_same_output_as_run() {
    let output = super::run_async(shell("echo async"), Duration::from_secs(10))
      .await
      .expect("run ok");
    assert_eq!(output.stdout, "async");
    assert!(output.success);
  }
}
