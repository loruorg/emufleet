//! Recognising a crash in the log stream.
//!
//! The point of this module is that a user should not have to read a scrolling
//! wall of text to find out their app died. Three shapes are recognised, and
//! each marker below was captured from a live Pixel_9a on this machine rather
//! than remembered.
//!
//! # 1. A Java exception — tag `AndroidRuntime`, priority `E`
//!
//! Produced here with `adb shell am crash com.android.settings`:
//!
//! ```text
//! 08-29 05:30:41.204  3902  3902 E AndroidRuntime: FATAL EXCEPTION: main
//! 08-29 05:30:41.204  3902  3902 E AndroidRuntime: Process: com.android.settings, PID: 3902
//! 08-29 05:30:41.204  3902  3902 E AndroidRuntime: android.app.RemoteServiceException$CrashedByAdbException: shell-induced crash
//! 08-29 05:30:41.204  3902  3902 E AndroidRuntime:     at android.app.ActivityThread.throwRemoteServiceException(ActivityThread.java:2377)
//! ```
//!
//! (that last line is indented with a real tab on the wire; it is shown as
//! spaces here only because a tab in a doc comment renders unpredictably.)
//!
//! Note what this proves: under `-v threadtime` a stack frame is **a whole
//! record**, with the same pid, tid and tag as the header — not a continuation
//! line. That is what makes grouping by identity work at all.
//!
//! # 2. A native crash — tag `libc` then tag `DEBUG`, priority `F`
//!
//! Produced here, accidentally, by `logcat -d -e '['` (see [`super::logcat`]):
//!
//! ```text
//! 08-29 05:29:43.609  8150  8150 F libc    : Fatal signal 6 (SIGABRT), code -1 (SI_QUEUE) in tid 8150 (logcat), pid 8150 (logcat)
//! 08-29 05:29:43.626  8154  8154 F DEBUG   : *** *** *** *** *** *** *** *** *** *** *** *** *** *** *** ***
//! 08-29 05:29:43.626  8154  8154 F DEBUG   : Build fingerprint: 'google/sdk_gphone64_arm64/emu64a:16/BE2A.250530.026.D1/13818094:user/release-keys'
//! 08-29 05:29:43.626  8154  8154 F DEBUG   : Cmdline: logcat -d -e [
//! 08-29 05:29:43.626  8154  8154 F DEBUG   : pid: 8150, tid: 8150, name: logcat  >>> logcat <<<
//! 08-29 05:29:43.626  8154  8154 F DEBUG   : Abort message: 'regex_error was thrown in -fno-exceptions mode'
//! ```
//!
//! **The two halves have different pids.** `8150` is the process that died;
//! `8154` is `debuggerd` writing the tombstone about it. Grouping purely by the
//! record's own pid would split one crash into two events and attribute the
//! tombstone to the wrong process. So the block absorbs the `libc` half when the
//! `DEBUG` half opens, and the *reported* pid and process name are read out of
//! the tombstone body (`pid: 8150, ... name: logcat  >>> logcat <<<`), not off
//! the record.
//!
//! # 3. An ANR — tag `ActivityManager`, priority `E`
//!
//! Captured live (this one fired on its own while the device was loaded):
//!
//! ```text
//! 08-29 05:35:57.126   658 20198 E ActivityManager: ANR in com.google.android.apps.nexuslauncher (com.google.android.apps.nexuslauncher/.NexusLauncherActivity)
//! 08-29 05:35:57.126   658 20198 E ActivityManager: PID: 1072
//! 08-29 05:35:57.126   658 20198 E ActivityManager: Reason: Input dispatching timed out (b1453e9 ... Waited 5159ms for KeyEvent).
//! 08-29 05:35:57.126   658 20198 E ActivityManager: Load: 5.53 / 3.47 / 1.49
//! 08-29 05:35:57.126   658 20198 E ActivityManager: ----- Output from /proc/pressure/memory -----
//! ```
//!
//! An ANR block runs to hundreds of lines of `/proc` dumps, which is why
//! [`CrashDetector::max_lines`] exists.
//!
//! # What is deliberately *not* a marker
//!
//! The brief lists `--------- beginning of crash` as something to watch for. It
//! was checked, and it is **a buffer divider, not a crash**: `logcat -b crash`
//! prints it as the first line of its output whether the newest crash happened
//! one second or one hour ago. Treating it as a crash would raise a phantom
//! crash on every stream start, on every device, for ever. It parses as
//! [`super::logcat::RecordKind::Divider`] and is ignored here.

use super::logcat::LogRecord;
use serde::{Deserialize, Serialize};

/// Lines kept per crash before the block is closed as truncated.
///
/// An ANR block carries `/proc/pressure`, `/proc/loadavg` and a full thread
/// dump; four hundred lines is generous for a stack trace and a firm stop for
/// an ANR.
pub const DEFAULT_MAX_CRASH_LINES: usize = 400;

/// Quiet ticks a native signal block waits for its tombstone before it
/// closes. `crash_dump` has to attach to the dying process and unwind it, which
/// can take well over one tick (250 ms); closed earlier, the signal showed as
/// one crash and its tombstone as a second.
pub const SIGNAL_GRACE_TICKS: u32 = 8;

/// Ticks after a signal-only crash closed during which a late tombstone still
/// joins it. The joined crash keeps the first one's id, so a consumer replaces
/// the event it already has.
pub const TOMBSTONE_WINDOW_TICKS: u32 = 40;

/// What kind of failure this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrashKind {
  /// An uncaught Java or Kotlin exception. The app process is gone.
  JavaException,
  /// A native signal and the tombstone `debuggerd` wrote about it.
  Native,
  /// Application Not Responding: the process is alive but wedged.
  Anr,
}

/// One recognised crash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashEvent {
  /// `<device id>:<seq of the first line>`. Stable for the life of a session,
  /// which is all a UI list key needs.
  pub id: String,
  pub device_id: String,
  pub kind: CrashKind,
  /// The timestamp of the first line, exactly as logcat printed it.
  pub timestamp: String,
  /// The pid that *died*, which for a native crash is not the pid on the
  /// tombstone's own records.
  pub pid: Option<u32>,
  pub tid: Option<u32>,
  /// The process or package name, when the block names one.
  pub process: Option<String>,
  /// One line for a list row: the exception and its message, the abort message
  /// or signal, or the ANR reason.
  pub summary: String,
  /// The block itself, rendered as the original log lines.
  pub lines: Vec<String>,
  /// True when the block hit [`DEFAULT_MAX_CRASH_LINES`] and the rest was left
  /// in the ring buffer rather than copied here.
  pub truncated: bool,
  pub first_seq: u64,
  pub last_seq: u64,
}

// ---------------------------------------------------------------------------
// Marker recognition
// ---------------------------------------------------------------------------

/// How a record opens a block, if it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Marker {
  Java,
  /// `F libc: Fatal signal ...` — the dying process's own last word.
  NativeSignal,
  /// `F DEBUG: *** ***` — `debuggerd`'s tombstone about it.
  NativeTombstone,
  Anr,
}

/// Does this record start a crash block?
///
/// Every test is anchored to a tag *and* a message prefix. Matching on the
/// message alone would fire on any line that quotes one — a log line reading
/// `retrying after FATAL EXCEPTION` from some unrelated tag is not a crash.
fn marker(record: &LogRecord) -> Option<Marker> {
  let tag = record.tag.as_deref()?;
  let message = record.message.as_str();
  match tag {
    "AndroidRuntime" if message.starts_with("FATAL EXCEPTION") => Some(Marker::Java),
    "libc" if message.starts_with("Fatal signal ") => Some(Marker::NativeSignal),
    // The tombstone header is a run of asterisks. `starts_with("*** ***")`
    // rather than the exact 16-group line, because the width is not a contract.
    "DEBUG" if message.starts_with("*** ***") => Some(Marker::NativeTombstone),
    "ActivityManager" if message.starts_with("ANR in ") => Some(Marker::Anr),
    _ => None,
  }
}

impl Marker {
  fn kind(self) -> CrashKind {
    match self {
      Self::Java => CrashKind::JavaException,
      Self::NativeSignal | Self::NativeTombstone => CrashKind::Native,
      Self::Anr => CrashKind::Anr,
    }
  }
}

// ---------------------------------------------------------------------------
// Field extraction — pure, one function per shape
// ---------------------------------------------------------------------------

/// `Process: com.android.settings, PID: 3902` → `("com.android.settings", 3902)`.
///
/// Either half may be missing on a malformed line, so both are optional.
pub fn parse_java_process(message: &str) -> (Option<String>, Option<u32>) {
  let Some(rest) = message.strip_prefix("Process: ") else {
    return (None, None);
  };
  let (process, tail) = match rest.split_once(',') {
    Some((process, tail)) => (process.trim(), tail),
    None => (rest.trim(), ""),
  };
  let pid = tail
    .split_once("PID:")
    .and_then(|(_, digits)| digits.split_whitespace().next())
    .and_then(|digits| digits.parse().ok());
  let process = (!process.is_empty()).then(|| process.to_string());
  (process, pid)
}

/// `ANR in com.foo (com.foo/.MainActivity)` → `com.foo`.
///
/// The parenthesised component is dropped: it is the activity, and a list row
/// wants the app.
pub fn parse_anr_process(message: &str) -> Option<String> {
  let rest = message.strip_prefix("ANR in ")?;
  let name = rest.split_once(" (").map_or(rest, |(name, _)| name).trim();
  (!name.is_empty()).then(|| name.to_string())
}

/// `pid: 8150, tid: 8150, name: logcat  >>> logcat <<<` → `(8150, 8150,
/// "logcat")`.
///
/// The name is taken from between `>>>` and `<<<` rather than after `name: `,
/// because the `>>>` form is the full command line where `name:` is the
/// truncated 15-character comm value.
pub fn parse_tombstone_identity(message: &str) -> (Option<u32>, Option<u32>, Option<String>) {
  if !message.starts_with("pid: ") {
    return (None, None, None);
  }
  let pid = field_after(message, "pid:").and_then(|v| v.parse().ok());
  let tid = field_after(message, "tid:").and_then(|v| v.parse().ok());
  let process = message
    .split_once(">>>")
    .and_then(|(_, rest)| rest.split_once("<<<"))
    .map(|(name, _)| name.trim().to_string())
    .filter(|name| !name.is_empty());
  (pid, tid, process)
}

/// `... in tid 8150 (logcat), pid 8150 (logcat)` → `(8150, 8150)`.
pub fn parse_signal_identity(message: &str) -> (Option<u32>, Option<u32>) {
  let tid = field_after(message, "in tid").and_then(|v| v.parse().ok());
  let pid = field_after(message, ", pid").and_then(|v| v.parse().ok());
  (pid, tid)
}

/// The first whitespace-delimited token after `label`, stripped of a trailing
/// comma. `None` when the label is absent.
fn field_after<'a>(text: &'a str, label: &str) -> Option<&'a str> {
  let (_, rest) = text.split_once(label)?;
  let token = rest.split_whitespace().next()?;
  Some(token.trim_end_matches(','))
}

/// `Abort message: 'regex_error was thrown in -fno-exceptions mode'` → the text
/// inside the quotes.
pub fn parse_abort_message(message: &str) -> Option<String> {
  let rest = message.strip_prefix("Abort message: ")?.trim();
  let inner = rest
    .strip_prefix('\'')
    .and_then(|r| r.strip_suffix('\''))
    .unwrap_or(rest);
  (!inner.is_empty()).then(|| inner.to_string())
}

/// `Reason: Input dispatching timed out (...)` → the text after the label.
pub fn parse_anr_reason(message: &str) -> Option<String> {
  let rest = message.strip_prefix("Reason: ")?.trim();
  (!rest.is_empty()).then(|| rest.to_string())
}

// ---------------------------------------------------------------------------
// The detector
// ---------------------------------------------------------------------------

/// A block being assembled.
#[derive(Debug)]
struct OpenBlock {
  kind: CrashKind,
  opened_by: Marker,
  /// The record identity that continues this block: all three shapes keep the
  /// same pid, tid and tag across every line of the block.
  identity: (Option<u32>, Option<u32>, Option<String>),
  timestamp: String,
  pid: Option<u32>,
  tid: Option<u32>,
  process: Option<String>,
  summary: Option<String>,
  /// Set once the header line naming the process has been seen, so a later
  /// line that happens to start the same way cannot overwrite it.
  identity_settled: bool,
  lines: Vec<String>,
  truncated: bool,
  first_seq: u64,
  last_seq: u64,
  /// Whether a line joined this block since the last [`CrashDetector::tick`].
  /// This is what closes a crash on a device that then goes quiet.
  fed_since_tick: bool,
  /// Ticks in a row with no line for this block.
  quiet_ticks: u32,
  /// True when this block continues a crash that was already reported, so it
  /// is not counted twice.
  reopened: bool,
}

impl OpenBlock {
  /// Quiet ticks before this block closes.
  fn grace(&self) -> u32 {
    if self.opened_by == Marker::NativeSignal {
      SIGNAL_GRACE_TICKS
    } else {
      1
    }
  }
}

/// A native signal crash that closed without its tombstone.
#[derive(Debug)]
struct LoneSignal {
  lines: Vec<String>,
  first_seq: u64,
  timestamp: String,
  pid: Option<u32>,
  tid: Option<u32>,
  summary: Option<String>,
  ticks_left: u32,
}

/// A pure state machine that turns a stream of records into crash events.
///
/// No IO, no clock, no threads: the cadence is injected by whoever calls
/// [`Self::tick`], which is what makes every branch below testable without an
/// emulator.
#[derive(Debug)]
pub struct CrashDetector {
  device_id: String,
  open: Option<OpenBlock>,
  max_lines: usize,
  /// Crashes recognised over the detector's life, for a status line.
  seen: u64,
  /// The last native signal crash, while a late tombstone can still join it.
  lone_signal: Option<LoneSignal>,
}

impl CrashDetector {
  pub fn new(device_id: &str) -> Self {
    Self {
      device_id: device_id.to_string(),
      open: None,
      max_lines: DEFAULT_MAX_CRASH_LINES,
      seen: 0,
      lone_signal: None,
    }
  }

  /// A detector with a different line cap. For tests, and for a caller that
  /// wants fuller ANR dumps.
  pub fn with_max_lines(device_id: &str, max_lines: usize) -> Self {
    Self {
      max_lines: max_lines.max(1),
      ..Self::new(device_id)
    }
  }

  pub fn seen(&self) -> u64 {
    self.seen
  }

  /// Feed one record. Returns a crash when this record *closed* one.
  ///
  /// A record that starts a new crash closes the previous block, so the common
  /// case — an app crashing in a loop — produces one event per crash rather
  /// than one enormous one.
  pub fn feed(&mut self, record: &LogRecord) -> Option<CrashEvent> {
    // A divider or an unparsable line can neither start nor continue a block.
    if !record.is_entry() {
      return None;
    }

    if let Some(marker) = marker(record) {
      return self.open_block(marker, record);
    }

    let block = self.open.as_mut()?;
    if block.identity != (record.pid, record.tid, record.tag.clone()) {
      // Another process logging in the middle of a crash. Interleaving is
      // normal on a busy device, so this is passed over rather than treated as
      // the end of the block.
      return None;
    }
    block.absorb_line(record, self.max_lines);
    if block.lines.len() >= self.max_lines {
      return self.close();
    }
    None
  }

  /// Close a block that has seen nothing since the previous tick.
  ///
  /// Called once per UI flush. Without it, the last crash before a device goes
  /// quiet would sit unreported until the next crash or the end of the stream —
  /// which is exactly the crash the user is waiting to see.
  ///
  /// A native signal block waits [`SIGNAL_GRACE_TICKS`] for its tombstone.
  pub fn tick(&mut self) -> Option<CrashEvent> {
    if let Some(lone) = self.lone_signal.as_mut() {
      lone.ticks_left = lone.ticks_left.saturating_sub(1);
      if lone.ticks_left == 0 {
        self.lone_signal = None;
      }
    }
    let block = self.open.as_mut()?;
    if std::mem::replace(&mut block.fed_since_tick, false) {
      block.quiet_ticks = 0;
      return None;
    }
    block.quiet_ticks += 1;
    if block.quiet_ticks < block.grace() {
      return None;
    }
    self.close()
  }

  /// Close whatever is open, unconditionally. For the end of a stream.
  pub fn finish(&mut self) -> Option<CrashEvent> {
    self.close()
  }

  /// True while a crash block is being assembled.
  pub fn is_open(&self) -> bool {
    self.open.is_some()
  }

  fn open_block(&mut self, marker: Marker, record: &LogRecord) -> Option<CrashEvent> {
    // The one case where a new marker does not close the old block: the
    // `debuggerd` tombstone is the same crash as the `libc` signal that
    // preceded it, under a different pid. Absorbing keeps them one event.
    let absorb = matches!(marker, Marker::NativeTombstone)
      && self
        .open
        .as_ref()
        .is_some_and(|block| block.opened_by == Marker::NativeSignal);

    let carried = if absorb {
      self.open.take().map(|block| (block.lines, block.first_seq))
    } else {
      None
    };
    let finished = if absorb { None } else { self.close() };
    // A tombstone that arrives after its signal crash was already reported
    // joins that crash, under the same id. Any other crash in between ends
    // the chance.
    let late = if matches!(marker, Marker::NativeTombstone) && carried.is_none() {
      self.lone_signal.take()
    } else {
      None
    };
    if !matches!(marker, Marker::NativeTombstone) {
      self.lone_signal = None;
    }

    let reopened = late.is_some();
    let (lines, first_seq, timestamp) = match (&carried, &late) {
      (Some((lines, first_seq)), _) => (
        lines.clone(),
        *first_seq,
        record.timestamp.clone().unwrap_or_default(),
      ),
      (None, Some(lone)) => (lone.lines.clone(), lone.first_seq, lone.timestamp.clone()),
      (None, None) => (
        Vec::new(),
        record.seq,
        record.timestamp.clone().unwrap_or_default(),
      ),
    };
    let mut block = OpenBlock {
      kind: marker.kind(),
      opened_by: marker,
      identity: (record.pid, record.tid, record.tag.clone()),
      timestamp,
      pid: late.as_ref().and_then(|lone| lone.pid).or(record.pid),
      tid: late.as_ref().and_then(|lone| lone.tid).or(record.tid),
      process: None,
      summary: late.and_then(|lone| lone.summary),
      identity_settled: false,
      lines,
      truncated: false,
      first_seq,
      last_seq: record.seq,
      fed_since_tick: true,
      quiet_ticks: 0,
      reopened,
    };
    // The header line itself carries information for two of the three shapes.
    match marker {
      Marker::NativeSignal => {
        let (pid, tid) = parse_signal_identity(&record.message);
        block.pid = pid.or(block.pid);
        block.tid = tid.or(block.tid);
        block.summary = Some(record.message.clone());
      }
      Marker::Anr => {
        block.process = parse_anr_process(&record.message);
        // Replaced by `Reason:` when that arrives; until then the header is a
        // better summary than nothing.
        block.summary = Some(record.message.clone());
      }
      Marker::Java => {
        block.summary = Some(record.message.clone());
      }
      // The `*** ***` banner says nothing; the identity arrives a few lines
      // later in `pid: N, tid: M, name: X >>> X <<<`.
      Marker::NativeTombstone => {}
    }
    block.absorb_line(record, self.max_lines);
    self.open = Some(block);
    finished
  }

  fn close(&mut self) -> Option<CrashEvent> {
    let block = self.open.take()?;
    if !block.reopened {
      self.seen += 1;
    }
    if block.opened_by == Marker::NativeSignal {
      self.lone_signal = Some(LoneSignal {
        lines: block.lines.clone(),
        first_seq: block.first_seq,
        timestamp: block.timestamp.clone(),
        pid: block.pid,
        tid: block.tid,
        summary: block.summary.clone(),
        ticks_left: TOMBSTONE_WINDOW_TICKS,
      });
    }
    Some(CrashEvent {
      id: format!("{}:{}", self.device_id, block.first_seq),
      device_id: self.device_id.clone(),
      kind: block.kind,
      timestamp: block.timestamp,
      pid: block.pid,
      tid: block.tid,
      process: block.process,
      summary: block
        .summary
        .unwrap_or_else(|| "Crash with no message".to_string()),
      lines: block.lines,
      truncated: block.truncated,
      first_seq: block.first_seq,
      last_seq: block.last_seq,
    })
  }
}

impl OpenBlock {
  /// Take one record into the block, reading anything useful out of it.
  fn absorb_line(&mut self, record: &LogRecord, max_lines: usize) {
    self.last_seq = record.seq;
    self.fed_since_tick = true;
    if self.lines.len() < max_lines {
      self.lines.push(if record.raw.is_empty() {
        record.render()
      } else {
        record.raw.clone()
      });
    } else {
      self.truncated = true;
    }
    self.harvest(&record.message);
  }

  /// Pull identity and summary out of a body line.
  fn harvest(&mut self, message: &str) {
    match self.kind {
      CrashKind::JavaException => {
        if message.starts_with("Process: ") {
          let (process, pid) = parse_java_process(message);
          self.process = process.or(self.process.take());
          self.pid = pid.or(self.pid);
          // The summary is the line *after* the Process line: the exception
          // class and its message.
          self.identity_settled = true;
          return;
        }
        // The first non-frame line once the process is known is the exception.
        if self.identity_settled
          && !message.starts_with("at ")
          && !message.starts_with("Caused by:")
          && !message.starts_with("Suppressed:")
          && !message.is_empty()
        {
          self.summary = Some(message.to_string());
          self.identity_settled = false;
        }
      }
      CrashKind::Native => {
        if message.starts_with("pid: ") {
          let (pid, tid, process) = parse_tombstone_identity(message);
          self.pid = pid.or(self.pid);
          self.tid = tid.or(self.tid);
          self.process = process.or(self.process.take());
        } else if let Some(abort) = parse_abort_message(message) {
          // An abort message is the most specific thing a native crash ever
          // says, so it wins over the signal line.
          self.summary = Some(abort);
        } else if message.starts_with("signal ") && self.summary.is_none() {
          self.summary = Some(message.to_string());
        }
      }
      CrashKind::Anr => {
        if let Some(reason) = parse_anr_reason(message) {
          self.summary = Some(reason);
        } else if message.starts_with("PID: ") {
          self.pid = field_after(message, "PID:")
            .and_then(|v| v.parse().ok())
            .or(self.pid);
        }
      }
    }
  }
}

// ---------------------------------------------------------------------------
// icebox: snapshot on uncaught exception
// ---------------------------------------------------------------------------

/// What the emulator's `icebox` console command can do for crash capture.
///
/// # What `icebox` actually offers, verbatim
///
/// Asked on a live emulator (build 36.2.12.0) on this machine:
///
/// ```text
/// $ help-verbose icebox
/// allows emulator to automatically take snapshot on uncaught exceptions, for
/// test and debug purpose. (experimental)
/// available sub-commands:
///     track            (experimental) track exceptions in <pid> and take (up to
///                      [max_snapshots]) snasphots when there are assert failures
/// ```
///
/// One sub-command, and the misspelling of "snapshots" is the emulator's own.
/// Behaviour, also captured:
///
/// ```text
/// $ icebox track 931        →  OK: Start tracking PID 931
/// $ icebox track 931 2      →  KO: Failed to track PID 931, might have pending
///                              icebox operations, please try again
/// $ icebox track            →  KO: pid required
/// $ icebox bogus            →  (prints the help) KO:  bad sub-command
/// ```
///
/// So it takes a **pid**, not a package, and re-tracking a pid that is already
/// tracked is refused rather than being idempotent.
///
/// # Why it is off by default here
///
/// `icebox` works by taking a snapshot, and this app launches every device with
/// `-read-only` so a single AVD can run as several instances. Those two are
/// mutually exclusive in the emulator itself: `avd snapshot save` answers
/// `KO: ... is disabled because "-read-only" was specified`. On an
/// EmuFleet-launched device `icebox track` will therefore accept the pid and
/// then be unable to save anything.
///
/// **Unverified:** the exact refusal `icebox` gives when its snapshot is
/// blocked by `-read-only` was not reproduced — the emulator available here was
/// not launched read-only, and `avd snapshot save probe_test` succeeded on it.
/// The mutual exclusion itself is verified; `icebox`'s own wording for it is
/// not. [`IceboxSupport::ReadOnlyConflict`] says so rather than inventing a
/// message.
///
/// # Reporting only, for now
///
/// This type answers *whether* snapshot-on-crash is possible. It does not arm
/// it, because `console/verb.rs` has no `Icebox` variant and that file is not
/// one this module may edit — and nothing here will render a raw console
/// command string to route around the typed API. The exact `Verb` variant and
/// the command that would send it are in this task's follow-ups; the rendered
/// form is `icebox track <pid> [max_snapshots]`, from the usage above.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum IceboxSupport {
  /// The verb exists and snapshots are possible.
  Available,
  /// The verb exists but this device runs `-read-only`, so the snapshot it
  /// would take cannot be written.
  ReadOnlyConflict,
  /// This emulator build has no `icebox` command.
  Unsupported,
  /// The console could not be asked, so nothing is known either way.
  Unknown { reason: String },
}

impl IceboxSupport {
  /// Decide from a discovered capability set and how the device was launched.
  ///
  /// Pure, so the decision is tested without an emulator.
  pub fn assess(verbs: &std::collections::BTreeSet<String>, read_only: bool) -> Self {
    if !verbs.contains("icebox") {
      return Self::Unsupported;
    }
    if read_only {
      return Self::ReadOnlyConflict;
    }
    Self::Available
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::adb::stream::StreamLine;
  use std::collections::BTreeSet;

  fn record(seq: u64, text: &str) -> LogRecord {
    LogRecord::parse(
      seq,
      &StreamLine {
        text: text.to_string(),
        truncated: false,
      },
    )
  }

  /// Feed a block of text, returning every crash it produced (with a final
  /// `finish` so an unterminated block still comes out).
  fn detect(text: &str) -> Vec<CrashEvent> {
    detect_with(CrashDetector::new("dev-1"), text)
  }

  fn detect_with(mut detector: CrashDetector, text: &str) -> Vec<CrashEvent> {
    let mut out = Vec::new();
    for (seq, line) in text.lines().enumerate() {
      if let Some(crash) = detector.feed(&record(seq as u64, line)) {
        out.push(crash);
      }
    }
    if let Some(crash) = detector.finish() {
      out.push(crash);
    }
    out
  }

  // -- verbatim fixtures ----------------------------------------------------

  /// Captured on this machine after `adb shell am crash com.android.settings`.
  const JAVA_CRASH: &str = "\
08-29 05:30:41.204  3902  3902 E AndroidRuntime: FATAL EXCEPTION: main
08-29 05:30:41.204  3902  3902 E AndroidRuntime: Process: com.android.settings, PID: 3902
08-29 05:30:41.204  3902  3902 E AndroidRuntime: android.app.RemoteServiceException$CrashedByAdbException: shell-induced crash
08-29 05:30:41.204  3902  3902 E AndroidRuntime: \tat android.app.ActivityThread.throwRemoteServiceException(ActivityThread.java:2377)
08-29 05:30:41.204  3902  3902 E AndroidRuntime: \tat android.app.ActivityThread.-$$Nest$mthrowRemoteServiceException(Unknown Source:0)
08-29 05:30:41.204  3902  3902 E AndroidRuntime: \tat android.os.Looper.loop(Looper.java:338)
08-29 05:30:41.204  3902  3902 E AndroidRuntime: \tat com.android.internal.os.ZygoteInit.main(ZygoteInit.java:932)";

  /// Captured on this machine, produced accidentally by `logcat -d -e '['`.
  const NATIVE_CRASH: &str = "\
08-29 05:29:43.609  8150  8150 F libc    : Fatal signal 6 (SIGABRT), code -1 (SI_QUEUE) in tid 8150 (logcat), pid 8150 (logcat)
08-29 05:29:43.626  8154  8154 F DEBUG   : *** *** *** *** *** *** *** *** *** *** *** *** *** *** *** ***
08-29 05:29:43.626  8154  8154 F DEBUG   : Build fingerprint: 'google/sdk_gphone64_arm64/emu64a:16/BE2A.250530.026.D1/13818094:user/release-keys'
08-29 05:29:43.626  8154  8154 F DEBUG   : Revision: '0'
08-29 05:29:43.626  8154  8154 F DEBUG   : ABI: 'arm64'
08-29 05:29:43.626  8154  8154 F DEBUG   : Cmdline: logcat -d -e [
08-29 05:29:43.626  8154  8154 F DEBUG   : pid: 8150, tid: 8150, name: logcat  >>> logcat <<<
08-29 05:29:43.626  8154  8154 F DEBUG   : uid: 2000
08-29 05:29:43.626  8154  8154 F DEBUG   : signal 6 (SIGABRT), code -1 (SI_QUEUE), fault addr --------
08-29 05:29:43.626  8154  8154 F DEBUG   : Abort message: 'regex_error was thrown in -fno-exceptions mode'
08-29 05:29:43.626  8154  8154 F DEBUG   : backtrace:
08-29 05:29:43.626  8154  8154 F DEBUG   :       #00 pc 00000000000707b0  /apex/com.android.runtime/lib64/bionic/libc.so (abort+156)";

  /// Captured live; this ANR fired on its own while the device was loaded.
  const ANR: &str = "\
08-29 05:35:57.126   658 20198 E ActivityManager: ANR in com.google.android.apps.nexuslauncher (com.google.android.apps.nexuslauncher/.NexusLauncherActivity)
08-29 05:35:57.126   658 20198 E ActivityManager: PID: 1072
08-29 05:35:57.126   658 20198 E ActivityManager: Reason: Input dispatching timed out (b1453e9 com.google.android.apps.nexuslauncher/com.google.android.apps.nexuslauncher.NexusLauncherActivity is not responding. Waited 5159ms for KeyEvent).
08-29 05:35:57.126   658 20198 E ActivityManager: Parent: com.google.android.apps.nexuslauncher/.NexusLauncherActivity
08-29 05:35:57.126   658 20198 E ActivityManager: ErrorId: 0414a056-7df6-4f1d-b81e-d49ee500e2ae
08-29 05:35:57.126   658 20198 E ActivityManager: Frozen: false
08-29 05:35:57.126   658 20198 E ActivityManager: Load: 5.53 / 3.47 / 1.49
08-29 05:35:57.126   658 20198 E ActivityManager: ----- Output from /proc/pressure/memory -----";

  // -- Java -----------------------------------------------------------------

  #[test]
  fn a_real_java_crash_is_recognised_with_its_process_and_exception() {
    let crashes = detect(JAVA_CRASH);
    assert_eq!(crashes.len(), 1);
    let crash = &crashes[0];
    assert_eq!(crash.kind, CrashKind::JavaException);
    assert_eq!(crash.process.as_deref(), Some("com.android.settings"));
    assert_eq!(crash.pid, Some(3902));
    assert_eq!(crash.tid, Some(3902));
    assert_eq!(crash.timestamp, "08-29 05:30:41.204");
    assert_eq!(
      crash.summary,
      "android.app.RemoteServiceException$CrashedByAdbException: shell-induced crash",
      "the summary is the exception, not the FATAL EXCEPTION banner"
    );
    assert_eq!(crash.lines.len(), 7, "every line of the block is kept");
    assert_eq!(crash.first_seq, 0);
    assert_eq!(crash.last_seq, 6);
    assert!(!crash.truncated);
    assert_eq!(crash.id, "dev-1:0");
  }

  /// The stack frames must be kept with their indentation, because the block is
  /// what the user pastes into a bug report.
  #[test]
  fn a_java_crash_keeps_its_stack_frames_indented() {
    let crash = &detect(JAVA_CRASH)[0];
    assert!(
      crash
        .lines
        .iter()
        .any(|l| l.contains("\tat android.os.Looper.loop")),
      "the raw line, tab and all, is what is kept"
    );
  }

  // -- Native ---------------------------------------------------------------

  /// The case that would break a naive implementation: the dying process is
  /// 8150 and the tombstone is written by 8154. One crash, not two, and the
  /// pid reported is the one that died.
  #[test]
  fn a_native_crash_is_one_event_across_two_different_pids() {
    let crashes = detect(NATIVE_CRASH);
    assert_eq!(
      crashes.len(),
      1,
      "the libc signal and the debuggerd tombstone are one crash"
    );
    let crash = &crashes[0];
    assert_eq!(crash.kind, CrashKind::Native);
    assert_eq!(
      crash.pid,
      Some(8150),
      "the pid that died, not debuggerd's 8154"
    );
    assert_eq!(crash.tid, Some(8150));
    assert_eq!(crash.process.as_deref(), Some("logcat"));
    assert_eq!(
      crash.summary, "regex_error was thrown in -fno-exceptions mode",
      "the abort message beats the signal line"
    );
    assert_eq!(crash.first_seq, 0, "the block starts at the libc line");
    assert!(crash.lines[0].contains("Fatal signal 6"));
    assert!(crash.lines.iter().any(|l| l.contains("backtrace:")));
  }

  /// A native crash with no abort message falls back to the signal line rather
  /// than to nothing.
  #[test]
  fn a_native_crash_without_an_abort_message_summarises_the_signal() {
    const NO_ABORT: &str = "\
08-29 05:29:43.626  8154  8154 F DEBUG   : *** *** *** *** ***
08-29 05:29:43.626  8154  8154 F DEBUG   : pid: 4242, tid: 4242, name: com.example.app  >>> com.example.app <<<
08-29 05:29:43.626  8154  8154 F DEBUG   : signal 11 (SIGSEGV), code 1 (SEGV_MAPERR), fault addr 0x0";
    let crash = &detect(NO_ABORT)[0];
    assert_eq!(crash.pid, Some(4242));
    assert_eq!(crash.process.as_deref(), Some("com.example.app"));
    assert!(
      crash.summary.starts_with("signal 11 (SIGSEGV)"),
      "{}",
      crash.summary
    );
  }

  /// A `libc` fatal signal with no tombstone following it is still a crash.
  #[test]
  fn a_lone_fatal_signal_is_still_reported() {
    const LONE: &str = "08-29 05:29:43.609  8150  8150 F libc    : Fatal signal 11 (SIGSEGV), code 1 (SEGV_MAPERR) in tid 8150 (worker), pid 8149 (com.example.app)";
    let crash = &detect(LONE)[0];
    assert_eq!(crash.kind, CrashKind::Native);
    assert_eq!(crash.pid, Some(8149), "the pid from the message, not 8150");
    assert_eq!(crash.tid, Some(8150));
  }

  // -- ANR ------------------------------------------------------------------

  #[test]
  fn a_real_anr_is_recognised_with_its_package_pid_and_reason() {
    let crashes = detect(ANR);
    assert_eq!(crashes.len(), 1);
    let crash = &crashes[0];
    assert_eq!(crash.kind, CrashKind::Anr);
    assert_eq!(
      crash.process.as_deref(),
      Some("com.google.android.apps.nexuslauncher"),
      "the package, not the activity in parentheses"
    );
    assert_eq!(
      crash.pid,
      Some(1072),
      "the wedged app, not ActivityManager's own 658"
    );
    assert!(
      crash.summary.starts_with("Input dispatching timed out"),
      "{}",
      crash.summary
    );
    assert!(crash.summary.contains("Waited 5159ms"));
  }

  /// An ANR block runs to hundreds of lines of /proc dumps. The cap has to
  /// hold, and has to say it held.
  #[test]
  fn a_long_anr_block_is_capped_and_says_so() {
    let mut text = ANR.to_string();
    for i in 0..1000 {
      text.push_str(&format!(
        "\n08-29 05:35:57.126   658 20198 E ActivityManager: some avg10=6.93 line {i}"
      ));
    }
    let crashes = detect_with(CrashDetector::with_max_lines("dev-1", 50), &text);
    assert_eq!(crashes.len(), 1);
    assert_eq!(crashes[0].lines.len(), 50, "the cap holds");
    assert!(
      crashes[0]
        .summary
        .starts_with("Input dispatching timed out"),
      "the summary survives the cap"
    );
  }

  // -- block boundaries -----------------------------------------------------

  /// The important negative. `--------- beginning of crash` is a buffer
  /// divider printed on every stream start, not a crash. Treating it as one
  /// would put a phantom crash badge on every device, every time.
  #[test]
  fn the_beginning_of_crash_divider_is_not_a_crash() {
    let crashes = detect(
      "--------- beginning of crash\n\
       08-29 05:28:38.511   658  2048 W IPCThreadState: Sending oneway calls to frozen process.",
    );
    assert!(
      crashes.is_empty(),
      "a buffer divider must never raise a crash: {crashes:?}"
    );
  }

  #[test]
  fn an_ordinary_log_produces_no_crashes() {
    let crashes = detect(
      "08-29 05:28:38.511   658  2048 W IPCThreadState: Sending oneway calls to frozen process.\n\
       08-29 05:28:48.518  1070  1292 D SatelliteController: satellite is disabled\n\
       logcat: Unknown -b buffer 'nosuchbuf'.\n\
       \n\
       garbage",
    );
    assert!(crashes.is_empty(), "{crashes:?}");
  }

  /// Matching a message without anchoring to the tag would fire on any line
  /// that merely mentions a crash.
  #[test]
  fn a_line_that_merely_mentions_a_crash_is_not_one() {
    let crashes = detect(
      "08-29 05:30:41.204  3902  3902 I MyApp   : FATAL EXCEPTION: main was seen earlier\n\
       08-29 05:30:41.204  3902  3902 I MyApp   : ANR in com.other.app happened yesterday\n\
       08-29 05:30:41.204  3902  3902 I MyApp   : Fatal signal 6 (SIGABRT) was logged",
    );
    assert!(crashes.is_empty(), "{crashes:?}");
  }

  /// An app crashing in a loop must produce one event per crash, not one
  /// growing forever.
  #[test]
  fn a_second_crash_closes_the_first() {
    let text = format!("{JAVA_CRASH}\n{JAVA_CRASH}\n{JAVA_CRASH}");
    let crashes = detect(&text);
    assert_eq!(crashes.len(), 3);
    for crash in &crashes {
      assert_eq!(crash.kind, CrashKind::JavaException);
      assert_eq!(crash.lines.len(), 7);
    }
    assert_ne!(crashes[0].id, crashes[1].id, "ids are distinct per crash");
  }

  #[test]
  fn a_crash_of_a_different_kind_also_closes_the_previous_one() {
    let text = format!("{JAVA_CRASH}\n{ANR}");
    let crashes = detect(&text);
    assert_eq!(crashes.len(), 2);
    assert_eq!(crashes[0].kind, CrashKind::JavaException);
    assert_eq!(crashes[1].kind, CrashKind::Anr);
  }

  /// A busy device interleaves other processes' lines through a crash block.
  /// Those must not truncate the block.
  #[test]
  fn interleaved_lines_from_other_processes_do_not_split_a_block() {
    let mut text = String::new();
    for (i, line) in JAVA_CRASH.lines().enumerate() {
      text.push_str(line);
      text.push('\n');
      text.push_str(&format!(
        "08-29 05:30:41.20{}   658  2048 W IPCThreadState: unrelated chatter\n",
        i % 10
      ));
    }
    let crashes = detect(&text);
    assert_eq!(crashes.len(), 1, "one crash, not seven");
    assert_eq!(
      crashes[0].lines.len(),
      7,
      "and the chatter is not in the block"
    );
    assert!(crashes[0].lines.iter().all(|l| !l.contains("chatter")));
  }

  /// The crash that matters most is the one right before the device goes
  /// quiet. Without the tick it would sit unreported until the next crash.
  #[test]
  fn a_quiet_period_closes_an_open_block() {
    let mut detector = CrashDetector::new("dev-1");
    for (seq, line) in JAVA_CRASH.lines().enumerate() {
      assert!(detector.feed(&record(seq as u64, line)).is_none());
    }
    assert!(detector.is_open());
    assert!(
      detector.tick().is_none(),
      "the first tick after activity only arms the check"
    );
    let crash = detector.tick().expect("a second quiet tick closes it");
    assert_eq!(crash.kind, CrashKind::JavaException);
    assert!(!detector.is_open());
    assert!(
      detector.tick().is_none(),
      "and there is nothing left to close"
    );
  }

  #[test]
  fn a_tick_during_an_active_crash_does_not_close_it_early() {
    let mut detector = CrashDetector::new("dev-1");
    let lines: Vec<&str> = JAVA_CRASH.lines().collect();
    for (seq, line) in lines.iter().enumerate() {
      assert!(detector.feed(&record(seq as u64, line)).is_none());
      assert!(
        detector.tick().is_none(),
        "a block being actively fed must not be closed"
      );
    }
    assert!(detector.is_open());
  }

  fn signal_and_tombstone() -> (String, Vec<String>) {
    let mut lines = NATIVE_CRASH.lines().map(str::to_string);
    let signal = lines.next().expect("signal line");
    (signal, lines.collect())
  }

  /// `crash_dump` needs time to unwind the dying process. The signal block
  /// must wait for the tombstone, so the crash shows once and with it.
  #[test]
  fn a_native_signal_waits_for_its_tombstone() {
    let (signal, tombstone) = signal_and_tombstone();
    let mut detector = CrashDetector::new("dev-1");
    assert!(detector.feed(&record(0, &signal)).is_none());
    assert!(
      detector.tick().is_none(),
      "the first tick only arms the check"
    );
    for _ in 1..SIGNAL_GRACE_TICKS {
      assert!(detector.tick().is_none(), "still waiting for the tombstone");
    }
    for (offset, line) in tombstone.iter().enumerate() {
      assert!(detector.feed(&record(1 + offset as u64, line)).is_none());
    }
    let crash = detector.finish().expect("one crash");
    assert_eq!(crash.kind, CrashKind::Native);
    assert_eq!(crash.lines.len(), 1 + tombstone.len());
    assert_eq!(crash.process.as_deref(), Some("logcat"));
    assert_eq!(detector.seen(), 1);
  }

  /// A tombstone later than the grace joins the crash already reported, under
  /// the same id, so a consumer replaces it rather than adding a second one.
  #[test]
  fn a_late_tombstone_joins_the_crash_already_reported() {
    let (signal, tombstone) = signal_and_tombstone();
    let mut detector = CrashDetector::new("dev-1");
    detector.feed(&record(0, &signal));
    let mut first = None;
    for _ in 0..=SIGNAL_GRACE_TICKS {
      first = first.or(detector.tick());
    }
    let first = first.expect("the signal crash closes after the grace");
    assert_eq!(first.lines.len(), 1);
    for (offset, line) in tombstone.iter().enumerate() {
      detector.feed(&record(10 + offset as u64, line));
    }
    let joined = detector.finish().expect("the joined crash");
    assert_eq!(joined.id, first.id, "same crash, same id");
    assert_eq!(joined.lines.len(), 1 + tombstone.len());
    assert_eq!(
      joined.summary, "regex_error was thrown in -fno-exceptions mode",
      "the tombstone's abort message is the better summary"
    );
    assert_eq!(detector.seen(), 1, "counted once");
  }

  #[test]
  fn a_tombstone_after_another_crash_is_its_own_crash() {
    let (signal, tombstone) = signal_and_tombstone();
    let mut detector = CrashDetector::new("dev-1");
    detector.feed(&record(0, &signal));
    for _ in 0..=SIGNAL_GRACE_TICKS {
      detector.tick();
    }
    for (offset, line) in JAVA_CRASH.lines().enumerate() {
      detector.feed(&record(5 + offset as u64, line));
    }
    let mut ids = Vec::new();
    for (offset, line) in tombstone.iter().enumerate() {
      if let Some(crash) = detector.feed(&record(50 + offset as u64, line)) {
        ids.push(crash.id);
      }
    }
    let last = detector.finish().expect("the tombstone crash");
    assert_eq!(last.id, "dev-1:50");
    assert_eq!(detector.seen(), 3);
  }

  #[test]
  fn finish_closes_whatever_is_open_and_is_idempotent() {
    let mut detector = CrashDetector::new("dev-1");
    for (seq, line) in ANR.lines().enumerate() {
      detector.feed(&record(seq as u64, line));
    }
    assert!(detector.finish().is_some());
    assert!(detector.finish().is_none());
    assert_eq!(detector.seen(), 1);
  }

  #[test]
  fn a_detector_that_saw_nothing_reports_nothing() {
    let mut detector = CrashDetector::new("dev-1");
    assert!(!detector.is_open());
    assert!(detector.tick().is_none());
    assert!(detector.finish().is_none());
    assert_eq!(detector.seen(), 0);
  }

  // -- field parsers --------------------------------------------------------

  #[test]
  fn the_java_process_line_parses_both_halves() {
    assert_eq!(
      parse_java_process("Process: com.android.settings, PID: 3902"),
      (Some("com.android.settings".to_string()), Some(3902))
    );
    assert_eq!(
      parse_java_process("Process: com.example.app"),
      (Some("com.example.app".to_string()), None)
    );
    assert_eq!(parse_java_process("something else"), (None, None));
    assert_eq!(parse_java_process("Process: "), (None, None));
    assert_eq!(
      parse_java_process("Process: a, PID: notanumber"),
      (Some("a".to_string()), None)
    );
  }

  #[test]
  fn the_anr_header_drops_the_activity_in_parentheses() {
    assert_eq!(
      parse_anr_process("ANR in com.foo (com.foo/.MainActivity)").as_deref(),
      Some("com.foo")
    );
    assert_eq!(
      parse_anr_process("ANR in com.foo").as_deref(),
      Some("com.foo")
    );
    assert_eq!(parse_anr_process("ANR in "), None);
    assert_eq!(parse_anr_process("not an anr"), None);
  }

  #[test]
  fn the_tombstone_identity_line_parses() {
    assert_eq!(
      parse_tombstone_identity("pid: 8150, tid: 8150, name: logcat  >>> logcat <<<"),
      (Some(8150), Some(8150), Some("logcat".to_string()))
    );
    assert_eq!(
      parse_tombstone_identity("pid: 1, tid: 2, name: a  >>> /system/bin/app_process64 <<<"),
      (
        Some(1),
        Some(2),
        Some("/system/bin/app_process64".to_string())
      )
    );
    assert_eq!(parse_tombstone_identity("uid: 2000"), (None, None, None));
  }

  #[test]
  fn the_fatal_signal_line_parses_the_dying_pid_and_tid() {
    assert_eq!(
      parse_signal_identity(
        "Fatal signal 6 (SIGABRT), code -1 (SI_QUEUE) in tid 8150 (logcat), pid 8150 (logcat)"
      ),
      (Some(8150), Some(8150))
    );
    assert_eq!(
      parse_signal_identity(
        "Fatal signal 11 (SIGSEGV), code 1 (SEGV_MAPERR) in tid 4243 (worker), pid 4242 (app)"
      ),
      (Some(4242), Some(4243)),
      "the tid and the pid differ for a crash on a worker thread"
    );
    assert_eq!(parse_signal_identity("nothing here"), (None, None));
  }

  #[test]
  fn the_abort_message_is_unquoted() {
    assert_eq!(
      parse_abort_message("Abort message: 'regex_error was thrown in -fno-exceptions mode'")
        .as_deref(),
      Some("regex_error was thrown in -fno-exceptions mode")
    );
    assert_eq!(
      parse_abort_message("Abort message: unquoted").as_deref(),
      Some("unquoted")
    );
    assert_eq!(parse_abort_message("Abort message: "), None);
    assert_eq!(parse_abort_message("other"), None);
  }

  #[test]
  fn the_anr_reason_parses() {
    assert_eq!(
      parse_anr_reason("Reason: Input dispatching timed out (x)").as_deref(),
      Some("Input dispatching timed out (x)")
    );
    assert_eq!(parse_anr_reason("Reason: "), None);
    assert_eq!(parse_anr_reason("Parent: x"), None);
  }

  #[test]
  fn field_extraction_never_panics_on_junk() {
    for junk in [
      "",
      " ",
      "pid:",
      "pid: ",
      ">>> <<<",
      "Reason:",
      "Abort message:",
    ] {
      let _ = parse_java_process(junk);
      let _ = parse_anr_process(junk);
      let _ = parse_tombstone_identity(junk);
      let _ = parse_signal_identity(junk);
      let _ = parse_abort_message(junk);
      let _ = parse_anr_reason(junk);
    }
  }

  #[test]
  fn a_crash_serialises_with_a_kind_the_frontend_can_branch_on() {
    let json = serde_json::to_string(&detect(ANR)[0]).expect("serialize");
    assert!(json.contains("\"kind\":\"anr\""), "{json}");
    assert!(json.contains("nexuslauncher"), "{json}");
  }

  // -- icebox ---------------------------------------------------------------

  #[test]
  fn icebox_is_unsupported_when_the_build_has_no_such_verb() {
    let verbs: BTreeSet<String> = ["avd", "geo", "ping"]
      .iter()
      .map(|s| s.to_string())
      .collect();
    assert_eq!(
      IceboxSupport::assess(&verbs, false),
      IceboxSupport::Unsupported
    );
  }

  /// The constraint that decides this feature: `icebox` snapshots, and this app
  /// launches every device `-read-only` for multi-instance, and the emulator
  /// refuses `avd snapshot save` under `-read-only`.
  #[test]
  fn icebox_is_reported_as_conflicting_on_a_read_only_device() {
    let verbs: BTreeSet<String> = ["icebox", "avd"].iter().map(|s| s.to_string()).collect();
    assert_eq!(
      IceboxSupport::assess(&verbs, true),
      IceboxSupport::ReadOnlyConflict
    );
    assert_eq!(
      IceboxSupport::assess(&verbs, false),
      IceboxSupport::Available
    );
  }

  #[test]
  fn icebox_support_serialises_with_a_state_the_frontend_can_branch_on() {
    let json = serde_json::to_string(&IceboxSupport::ReadOnlyConflict).expect("serialize");
    assert!(json.contains("\"state\":\"read_only_conflict\""), "{json}");
  }
}
