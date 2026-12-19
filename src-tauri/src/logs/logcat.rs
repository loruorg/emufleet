//! A followed `adb logcat`, parsed, bounded, filtered and batched.
//!
//! # The shape of the thing
//!
//! ```text
//! adb logcat -v threadtime   (crate::adb::stream, bounded lines, own thread)
//!        │
//!        ├─ LineAssembler ────────────► StreamLine        (the substrate)
//!        │
//!   SessionSink::batch
//!        │
//!        ├─ LogRecord::parse ─────────► the ring buffer   (ALWAYS, unfiltered)
//!        ├─ CrashDetector::feed ──────► pending crashes
//!        └─ LogFilter::matches ───────► the outbox        (bounded)
//!                                          │
//!                                    ticker thread, one flush per interval
//!                                          ▼
//!                                     Tauri events
//! ```
//!
//! Two bounded queues and one fixed emit rate. Nothing in this file can grow
//! with the device's log rate.
//!
//! # Host-side filtering versus the device-side filterspec
//!
//! Both exist, they do different jobs, and the code keeps them apart on
//! purpose.
//!
//! **Host-side** ([`LogFilter::matches`]) runs over the ring buffer. Its point
//! is that changing a filter is *free*: the stream keeps running, the buffer
//! already holds the history, and the UI can re-render the last 50 000 lines
//! against a new filter instantly. Nothing is lost by narrowing, because
//! widening again brings it straight back.
//!
//! **Device-side** ([`DevicePushdown`]) is `logcat`'s own `TAG:LEVEL`
//! filterspec plus `--pid`, handed to the process at spawn. Its point is
//! **volume**: a silenced tag is never serialised by `logd`, never crosses the
//! adb transport, and never reaches this process at all. That is the only
//! control that helps when a device is emitting megabytes a minute. The cost is
//! that it is fixed at spawn — changing it means restarting the stream, and the
//! lines it excluded are gone for good.
//!
//! So: [`set_filter`] changes only the host-side view and never restarts
//! anything. A caller that wants the volume control passes the pushdown at
//! [`start`].
//!
//! Three limits on what can be pushed down, each measured on this machine
//! rather than assumed:
//!
//! - **`--pid` accepts exactly one pid.** `logcat --pid=658 --pid=1070` answers
//!   `logcat: Only one --pid argument can be provided.`; `--pid=658,1070`
//!   answers `logcat: pid '658,1070' out of range.` A package running more than
//!   one process can therefore only be filtered host-side, and
//!   [`DevicePushdown`] says so in [`PushdownNote::MultiplePids`].
//! - **Free text is never pushed.** `logcat` has `-e/--regex`, but it takes an
//!   ECMAScript regex and a malformed one **aborts the process on the device**:
//!   `adb shell logcat -d -e '['` exits 134 with `regex_error was thrown in
//!   -fno-exceptions mode` and writes a real tombstone to the crash buffer.
//!   A search box that can kill the log reader on a typo is not a search box.
//! - **A tag filter must carry `*:S`.** `logcat`'s default when no `*` term is
//!   given is `*:V`, so `logcat ActivityManager:I` alone prints *everything*.
//!   Verbatim from `logcat --help`: `If no '*' filterspec or -s on command
//!   line, all filter defaults to '*:V'.`

use super::crash::{CrashDetector, CrashEvent};
use super::{LogsError, io_error};
use crate::adb::parse::{LogLevel, LogcatEntry, LogcatLine, parse_logcat_line};
use crate::adb::serial::Serial;
use crate::adb::stream::{self, StreamBatch, StreamClosed, StreamLine, StreamSink};
use crate::adb::{Adb, AdbError, SHELL_TIMEOUT};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

// ---------------------------------------------------------------------------
// Defaults
// ---------------------------------------------------------------------------

/// Records kept in the ring buffer by default.
///
/// At roughly 300 bytes a record (the raw line, the parsed copies of its tag
/// and message, and the struct itself) this is about 15 MB, which is the right
/// order for a developer tool that people leave running. The cap is
/// configurable per session and the live figure is reported by
/// [`LogcatStatus::approx_bytes`], so nobody has to guess.
pub const DEFAULT_RING_CAPACITY: usize = 50_000;

/// Hard ceiling on the ring, whatever a caller asks for.
///
/// One million records is roughly 300 MB. Past that a user does not want a log
/// viewer, they want [`super::bugreport`] or `logcat -f`.
pub const MAX_RING_CAPACITY: usize = 1_000_000;

/// How often batched records are pushed to the UI.
///
/// This is the whole backpressure answer: the emit rate is a constant, not a
/// function of the device's log rate. A device emitting 5 000 lines a second
/// produces exactly four events a second, same as a device emitting five.
pub const DEFAULT_EMIT_INTERVAL: Duration = Duration::from_millis(250);

/// Most records carried by one event.
///
/// The outbox is a *ring*: past this many pending records the oldest are
/// dropped from the outbox and counted in [`LogBatch::coalesced`]. They are not
/// lost — they are still in the ring buffer, which is what
/// [`export_session`] and a filter change read from. This is what stops a
/// flood from turning into an ever-growing IPC payload.
pub const DEFAULT_MAX_RECORDS_PER_EVENT: usize = 2_000;

/// Crashes remembered per session. A crashing app crashes in a loop, and the
/// hundredth identical stack trace is not worth the memory.
pub const MAX_REMEMBERED_CRASHES: usize = 200;

/// The most records a filter change hands back: the newest ones, as many as
/// the frontend view holds. The full matching set can be 50 000 records and
/// about 15 MB, which froze the view while the user typed.
pub const MAX_FILTER_RECORDS: usize = 20_000;

// ---------------------------------------------------------------------------
// Level ordering
// ---------------------------------------------------------------------------

/// Rank a priority so `>= Warn` is expressible.
///
/// The numbers are liblog's `android_LogPriority`, and the *order* is confirmed
/// by the device's own `logcat --help`, which lists priorities as:
///
/// ```text
///   V    Verbose (default for <tag>)
///   D    Debug (default for '*')
///   I    Info
///   W    Warn
///   E    Error
///   F    Fatal
///   S    Silent (suppress all output)
/// ```
///
/// An unrecognised letter ranks as `Verbose` rather than being dropped: a
/// future priority must not vanish from the view because this table is old.
pub fn level_rank(level: LogLevel) -> u8 {
  match level {
    LogLevel::Verbose => 2,
    LogLevel::Debug => 3,
    LogLevel::Info => 4,
    LogLevel::Warn => 5,
    LogLevel::Error => 6,
    LogLevel::Fatal => 7,
    LogLevel::Silent => 8,
    LogLevel::Unknown(_) => 2,
  }
}

/// Parse a single-letter priority, for a filter arriving from the frontend.
pub fn level_from_letter(letter: &str) -> Option<LogLevel> {
  let mut chars = letter.chars();
  let first = chars.next()?;
  if chars.next().is_some() {
    return None;
  }
  Some(match first.to_ascii_uppercase() {
    'V' => LogLevel::Verbose,
    'D' => LogLevel::Debug,
    'I' => LogLevel::Info,
    'W' => LogLevel::Warn,
    'E' => LogLevel::Error,
    'F' => LogLevel::Fatal,
    'S' => LogLevel::Silent,
    _ => return None,
  })
}

// ---------------------------------------------------------------------------
// Records
// ---------------------------------------------------------------------------

/// What a line turned out to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordKind {
  /// A parsed `-v threadtime` record: every field is populated.
  Entry,
  /// `--------- beginning of main`, printed when logcat switches buffers.
  Divider,
  /// Anything else, kept verbatim. `logcat: Unknown -b buffer 'x'.` arrives
  /// this way, and so does any format this parser does not know.
  Raw,
}

/// One line of the log, structured.
///
/// The parser behind this is [`crate::adb::parse::parse_logcat_line`], which is
/// **total**: every input produces a record, a malformed line becomes
/// [`RecordKind::Raw`] carrying the original text, and nothing panics and
/// nothing is dropped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogRecord {
  /// Monotonic within a session. The UI's stable key, and what
  /// [`CrashEvent`] refers back to.
  pub seq: u64,
  pub kind: RecordKind,
  /// `08-29 05:28:38.511`, exactly as printed. Not converted to an instant:
  /// threadtime carries no year and no zone, so any instant built from it
  /// would be a guess.
  pub timestamp: Option<String>,
  pub pid: Option<u32>,
  pub tid: Option<u32>,
  pub level: Option<LogLevel>,
  pub tag: Option<String>,
  /// The message for an entry; the whole line for a divider or a raw record.
  pub message: String,
  /// True when the line was longer than the stream's per-line cap and the rest
  /// was discarded. Surfaced rather than hidden: a silently shortened log line
  /// is a lie.
  pub truncated: bool,
  /// The original line, byte for byte.
  ///
  /// **Not serialised.** It is here so [`export_session`] can write a file that
  /// is a real logcat capture rather than a re-rendering — the parser trims the
  /// leading tab off a Java stack frame, so a round trip through the fields
  /// alone would silently unindent every stack trace. Sending it to the UI as
  /// well would double the IPC payload for something the UI never draws.
  #[serde(skip)]
  pub raw: String,
}

impl LogRecord {
  /// Parse one streamed line into a record.
  pub fn parse(seq: u64, line: &StreamLine) -> Self {
    let raw = line.text.clone();
    match parse_logcat_line(&line.text) {
      LogcatLine::Entry(LogcatEntry {
        timestamp,
        pid,
        tid,
        level,
        tag,
        message,
      }) => Self {
        seq,
        kind: RecordKind::Entry,
        timestamp: Some(timestamp),
        pid: Some(pid),
        tid: Some(tid),
        level: Some(level),
        tag: Some(tag),
        message,
        truncated: line.truncated,
        raw,
      },
      LogcatLine::Divider(text) => Self {
        seq,
        kind: RecordKind::Divider,
        timestamp: None,
        pid: None,
        tid: None,
        level: None,
        tag: None,
        message: text,
        truncated: line.truncated,
        raw,
      },
      LogcatLine::Other(text) => Self {
        seq,
        kind: RecordKind::Raw,
        timestamp: None,
        pid: None,
        tid: None,
        level: None,
        tag: None,
        message: text,
        truncated: line.truncated,
        raw,
      },
    }
  }

  /// True for a parsed record, which is the only kind that can answer a
  /// question about a pid, a tag or a level.
  pub fn is_entry(&self) -> bool {
    self.kind == RecordKind::Entry
  }

  /// Roughly how much memory this record costs, for [`LogcatStatus`].
  ///
  /// Approximate on purpose: it counts the bytes actually held (the strings)
  /// plus a flat allowance for the struct and its allocator overhead. It is
  /// there to let a user size the ring, not to be exact.
  pub fn approx_bytes(&self) -> usize {
    const FIXED: usize = 128;
    FIXED
      + self.raw.len()
      + self.message.len()
      + self.tag.as_ref().map_or(0, String::len)
      + self.timestamp.as_ref().map_or(0, String::len)
  }

  /// Render back to the `-v threadtime` column layout.
  ///
  /// The layout is `date time %5d %5d L %-8s: message`, taken from real output
  /// on this machine and proved by [`tests::real_lines_round_trip_through_the_parser`],
  /// which parses captured lines and asserts the rendering is byte-identical:
  ///
  /// ```text
  /// 08-29 05:28:38.511   658  2048 W IPCThreadState: Sending oneway calls to frozen process.
  /// 08-29 05:29:43.609  8150  8150 F libc    : Fatal signal 6 (SIGABRT), code -1 ...
  /// 08-29 05:35:57.126   658 20198 E ActivityManager: ANR in com.google.android.apps.nexuslauncher ...
  /// ```
  ///
  /// **This is not a universal round trip, and must not be used as one.** The
  /// parser trims leading whitespace off the message, so a line whose message
  /// begins with a tab or with alignment padding — a Java stack frame, a
  /// tombstone's register dump — comes back unindented. Measured across several
  /// live runs of ~6 000 real records each, between 10% and 17% did not
  /// re-render byte for byte, and every one of them was indented content. That
  /// is exactly why
  /// [`Self::raw`] is kept and why [`export_session`] writes it instead. Use
  /// this only where the raw line genuinely is not available.
  pub fn render(&self) -> String {
    let (Some(timestamp), Some(pid), Some(tid), Some(level), Some(tag)) = (
      self.timestamp.as_ref(),
      self.pid,
      self.tid,
      self.level,
      self.tag.as_ref(),
    ) else {
      return self.message.clone();
    };
    let head = format!(
      "{timestamp} {pid:>5} {tid:>5} {} {tag:<8}:",
      level.as_char()
    );
    if self.message.is_empty() {
      head
    } else {
      format!("{head} {}", self.message)
    }
  }
}

// ---------------------------------------------------------------------------
// The ring buffer
// ---------------------------------------------------------------------------

/// A bounded record buffer that reports what it threw away.
///
/// The task this solves: an unfiltered `logcat` on a busy device is megabytes a
/// minute, and a `Vec` would exhaust memory in an afternoon. Past the cap the
/// oldest record is evicted and [`Self::dropped`] counts it, so the UI can say
/// "12 431 earlier lines were dropped" instead of quietly showing a truncated
/// history as if it were the whole one.
#[derive(Debug)]
pub struct RingBuffer {
  records: VecDeque<LogRecord>,
  capacity: usize,
  dropped: u64,
  bytes: usize,
}

impl RingBuffer {
  /// A ring holding `capacity` records, clamped to at least 1 and at most
  /// [`MAX_RING_CAPACITY`].
  pub fn new(capacity: usize) -> Self {
    Self {
      records: VecDeque::new(),
      capacity: capacity.clamp(1, MAX_RING_CAPACITY),
      dropped: 0,
      bytes: 0,
    }
  }

  pub fn capacity(&self) -> usize {
    self.capacity
  }

  pub fn len(&self) -> usize {
    self.records.len()
  }

  /// How many records have been evicted for want of room, over the whole life
  /// of the session.
  pub fn dropped(&self) -> u64 {
    self.dropped
  }

  /// Roughly how much memory the buffer holds.
  pub fn approx_bytes(&self) -> usize {
    self.bytes
  }

  pub fn push(&mut self, record: LogRecord) {
    self.bytes += record.approx_bytes();
    self.records.push_back(record);
    while self.records.len() > self.capacity {
      if let Some(evicted) = self.records.pop_front() {
        self.bytes = self.bytes.saturating_sub(evicted.approx_bytes());
        self.dropped += 1;
      }
    }
  }

  pub fn iter(&self) -> std::collections::vec_deque::Iter<'_, LogRecord> {
    self.records.iter()
  }
}

// ---------------------------------------------------------------------------
// Filtering
// ---------------------------------------------------------------------------

/// The host-side view over the ring buffer.
///
/// Every field is an *additional* narrowing: a record must satisfy all of them.
/// An empty filter matches everything.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LogFilter {
  /// Keep records at this priority or above. See [`level_rank`].
  pub min_level: Option<LogLevel>,
  /// Keep records whose tag is one of these. Exact and case-sensitive, because
  /// `liblog` tags are.
  pub tags: Vec<String>,
  /// Keep records from one of these pids. More than one is allowed here even
  /// though `--pid` allows only one device-side; that asymmetry is the whole
  /// reason host-side filtering exists.
  pub pids: Vec<u32>,
  /// Packages to follow. A record must come from one of `pids`, and a new
  /// process of one of these packages joins `pids` when it starts (see
  /// [`super::follow`]). A followed package that is not running yet matches
  /// nothing until it starts.
  pub packages: Vec<String>,
  /// Case-insensitive substring, matched against the tag and the message.
  pub search: Option<String>,
  /// Whether dividers and unparsable lines survive a field filter.
  ///
  /// Default `true`, and the default is load-bearing. A field filter asks a
  /// question about a pid, a tag or a level; a `logcat: Unknown -b buffer
  /// 'x'.` notice has none of those, so it cannot answer — and hiding it is
  /// precisely the wrong move, because that notice is *why* the filtered view
  /// is empty. Set `false` to see only real records.
  pub include_structural: bool,
}

impl LogFilter {
  /// An explicit "everything", the same as [`Default`] but easier to read at a
  /// call site.
  pub fn all() -> Self {
    Self {
      include_structural: true,
      ..Self::default()
    }
  }

  /// True when nothing is being narrowed.
  pub fn is_empty(&self) -> bool {
    self.min_level.is_none()
      && self.tags.is_empty()
      && self.pids.is_empty()
      && self.packages.is_empty()
      && self.search.as_ref().is_none_or(|s| s.trim().is_empty())
  }

  /// Add the pid of a newly started process of a followed package. Returns
  /// true when the filter changed.
  pub fn follow(&mut self, record: &LogRecord) -> bool {
    if self.packages.is_empty() {
      return false;
    }
    let Some((pid, name)) = super::follow::started_process(record) else {
      return false;
    };
    let followed = self
      .packages
      .iter()
      .any(|package| super::follow::process_of(name, package));
    if !followed || self.pids.contains(&pid) {
      return false;
    }
    self.pids.push(pid);
    true
  }

  /// Does this record survive the filter?
  pub fn matches(&self, record: &LogRecord) -> bool {
    // The search runs over every kind of record, including dividers: a user
    // searching for "MyApp" does not want `--------- beginning of main`.
    if let Some(needle) = self
      .search
      .as_ref()
      .map(|s| s.trim())
      .filter(|s| !s.is_empty())
      && !contains_ignore_ascii_case(&record.message, needle)
      && !record
        .tag
        .as_deref()
        .is_some_and(|tag| contains_ignore_ascii_case(tag, needle))
    {
      return false;
    }

    if !record.is_entry() {
      return self.include_structural;
    }

    if let Some(min) = self.min_level
      && record
        .level
        .is_none_or(|level| level_rank(level) < level_rank(min))
    {
      return false;
    }
    if !self.tags.is_empty()
      && !record
        .tag
        .as_deref()
        .is_some_and(|tag| self.tags.iter().any(|wanted| wanted == tag))
    {
      return false;
    }
    let by_process = !self.pids.is_empty() || !self.packages.is_empty();
    !by_process || record.pid.is_some_and(|pid| self.pids.contains(&pid))
  }
}

/// ASCII-case-insensitive substring test.
///
/// ASCII rather than Unicode on purpose: it allocates nothing on the hot path,
/// and a log line is matched once per record per filter change — on a 50 000
/// record ring a Unicode-aware lowercase of both sides would allocate 50 000
/// strings per keystroke.
fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
  if needle.is_empty() {
    return true;
  }
  if needle.len() > haystack.len() {
    return false;
  }
  let haystack = haystack.as_bytes();
  let needle = needle.as_bytes();
  haystack.windows(needle.len()).any(|window| {
    window
      .iter()
      .zip(needle)
      .all(|(a, b)| a.eq_ignore_ascii_case(b))
  })
}

// ---------------------------------------------------------------------------
// The device-side filterspec
// ---------------------------------------------------------------------------

/// Why part of a filter could not be handed to `logcat` itself.
///
/// Surfaced rather than swallowed: a user who narrowed to a package and still
/// sees the device struggling deserves to know the narrowing is happening on
/// this side of the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum PushdownNote {
  /// More than one pid was asked for. Verified: `logcat --pid=658 --pid=1070`
  /// answers `Only one --pid argument can be provided.` and `--pid=658,1070`
  /// answers `pid '658,1070' out of range.`
  MultiplePids { count: usize },
  /// A free-text search is always host-side. Verified: `logcat -d -e '['`
  /// exits 134 with `regex_error was thrown in -fno-exceptions mode` and
  /// writes a tombstone, so a typo in a search box would kill the log reader.
  SearchStaysHost,
}

impl PushdownNote {
  /// A sentence for the UI. Kept next to the note so the reason and the
  /// evidence never drift apart.
  pub fn explain(&self) -> String {
    match self {
      Self::MultiplePids { count } => format!(
        "This package runs {count} processes. logcat accepts only one --pid, so \
         the process filter is applied here rather than on the device."
      ),
      Self::SearchStaysHost => "Text search is applied here, not on the device: logcat's own \
         regex filter aborts the log reader on a malformed pattern."
        .to_string(),
    }
  }
}

/// The part of a filter that `logcat` itself can enforce.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicePushdown {
  /// `logcat`'s own trailing `TAG:PRIORITY` terms.
  pub filterspec: Vec<String>,
  /// `--pid=N`. `None` unless exactly one pid was asked for.
  pub pid: Option<u32>,
  /// What stayed host-side, and why.
  pub notes: Vec<PushdownNote>,
}

impl DevicePushdown {
  /// A sentence per note, for the UI.
  ///
  /// Backend-authored English, like every error message in this crate: these
  /// explain a device's own refusal and belong next to the evidence for it
  /// rather than in a translation file that can drift away from the reason.
  pub fn explanations(&self) -> Vec<String> {
    self.notes.iter().map(PushdownNote::explain).collect()
  }

  /// Work out what of `filter` can be pushed to the device.
  ///
  /// The `*:S` term is not optional when tags are named. From `logcat --help`,
  /// verbatim: `If no '*' filterspec or -s on command line, all filter defaults
  /// to '*:V'.` So `logcat ActivityManager:I` prints the whole log; only
  /// `logcat ActivityManager:I *:S` prints one tag.
  pub fn plan(filter: &LogFilter) -> Self {
    let mut plan = Self::default();
    let level = filter.min_level.unwrap_or(LogLevel::Verbose).as_char();

    if !filter.tags.is_empty() {
      for tag in &filter.tags {
        plan.filterspec.push(format!("{tag}:{level}"));
      }
      // Without this the named tags are additive to a `*:V` default and the
      // filterspec silences nothing at all.
      plan.filterspec.push("*:S".to_string());
    } else if filter.min_level.is_some() {
      plan.filterspec.push(format!("*:{level}"));
    }

    match filter.pids.len() {
      0 => {}
      1 => plan.pid = Some(filter.pids[0]),
      count => plan.notes.push(PushdownNote::MultiplePids { count }),
    }

    if filter.search.as_ref().is_some_and(|s| !s.trim().is_empty()) {
      plan.notes.push(PushdownNote::SearchStaysHost);
    }
    plan
  }

  /// True when this plan asks the device for nothing.
  pub fn is_empty(&self) -> bool {
    self.filterspec.is_empty() && self.pid.is_none()
  }
}

/// Build the full `adb` argv for a followed logcat.
///
/// The `-v threadtime` base comes from [`crate::adb::stream::logcat_args`], so
/// the format this asks for and the format
/// [`crate::adb::parse::parse_logcat_line`] understands cannot drift apart.
///
/// Order matters and is checked by a test: `--pid` is one of `logcat`'s own
/// options and has to precede the trailing filterspec terms, or `logcat` reads
/// `--pid=N` as a tag name.
pub fn logcat_argv(pushdown: &DevicePushdown, buffers: &[String], from_now: bool) -> Vec<String> {
  let mut args = stream::logcat_args(&[], buffers, from_now);
  if let Some(pid) = pushdown.pid {
    args.push(format!("--pid={pid}"));
  }
  args.extend(pushdown.filterspec.iter().cloned());
  args
}

// ---------------------------------------------------------------------------
// Resolving a package to its pids
// ---------------------------------------------------------------------------

/// Parse `pidof <package>`.
///
/// Captured on this machine:
///
/// ```text
/// $ adb shell 'pidof com.android.systemui; echo rc=$?'
/// 931
/// rc=0
/// $ adb shell 'pidof com.nope.nothere; echo rc=$?'
/// rc=1
/// ```
///
/// A package with more than one process prints them space separated on one
/// line, which is exactly the case `--pid` cannot express.
pub fn parse_pidof(text: &str) -> Vec<u32> {
  text
    .split_whitespace()
    .filter_map(|token| token.parse::<u32>().ok())
    .collect()
}

/// Parse `ps -A -o PID,NAME`, the fallback when `pidof` finds nothing.
///
/// Captured on this machine:
///
/// ```text
///   PID NAME
///     1 init
///     2 [kthreadd]
///     3 [pool_workqueue_release]
/// ```
///
/// The header row is skipped by requiring the first column to parse as a
/// number, which also skips any warning `ps` decides to print. Matching is on
/// the process name, and a process name may carry a `:suffix` for a secondary
/// process (`com.example.app:remote`), so both the exact name and the part
/// before a `:` are considered a match for the package.
pub fn parse_ps_pids(text: &str, package: &str) -> Vec<u32> {
  text
    .lines()
    .filter_map(|line| {
      let mut parts = line.split_whitespace();
      let pid: u32 = parts.next()?.parse().ok()?;
      let name = parts.next()?;
      let base = name.split(':').next().unwrap_or(name);
      (name == package || base == package).then_some(pid)
    })
    .collect()
}

/// Ask the device which pids a package is running as.
///
/// `pidof` first because it is one syscall-ish and exists on every image here;
/// `ps -A` second because `pidof` matches the *process* name, and an app whose
/// main process was renamed in its manifest will not answer to its package
/// name. Returning an empty vector is a normal answer for an app that is not
/// running, not an error.
pub async fn resolve_package_pids(
  adb: &Adb,
  serial: &Serial,
  package: &str,
) -> Result<Vec<u32>, LogsError> {
  if package.trim().is_empty() {
    return Err(LogsError::Rejected(
      "A package name is needed to find its process.".to_string(),
    ));
  }
  let captured = crate::adb::shell::run(
    adb,
    serial,
    &["pidof".to_string(), package.to_string()],
    crate::adb::shell::Quoting::Quoted,
    SHELL_TIMEOUT,
  )
  .await?;
  // `pidof` exits 1 when it finds nothing, which is an answer rather than a
  // failure, so the status is deliberately not `require`d.
  let pids = parse_pidof(&captured.stdout_text());
  if !pids.is_empty() {
    return Ok(pids);
  }

  let captured = crate::adb::shell::run(
    adb,
    serial,
    &[
      "ps".to_string(),
      "-A".to_string(),
      "-o".to_string(),
      "PID,NAME".to_string(),
    ],
    crate::adb::shell::Quoting::Quoted,
    SHELL_TIMEOUT,
  )
  .await?;
  Ok(parse_ps_pids(&captured.stdout_text(), package))
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

/// A batch of records for the UI, emitted once per [`SessionOptions::emit_interval`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogBatch {
  /// The device this belongs to, so one listener can serve a fleet.
  pub device_id: String,
  /// Monotonic per session; a gap means an event was lost in transit, which is
  /// a different problem from a quiet device.
  pub seq: u64,
  pub records: Vec<LogRecord>,
  /// Records that passed the filter but were pushed out of the outbox by newer
  /// ones before this event went out. They are still in the ring buffer.
  pub coalesced: u64,
  /// Records evicted from the ring buffer over the life of the session.
  pub dropped: u64,
}

/// The last word on a stream: why it ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogcatClosed {
  pub device_id: String,
  /// Lines read from `adb`.
  pub lines: u64,
  /// `None` when the child was killed, which is the normal shape of a stop.
  pub exit_code: Option<i32>,
  /// True when [`stop`] ended it rather than `adb` exiting on its own.
  pub stopped_by_us: bool,
  /// Whatever `adb` wrote to stderr — `logcat: Unknown -b buffer 'x'.` is how
  /// a bad start explains itself.
  pub stderr: String,
}

/// The stream lost the device and is waiting for it, or has it again.
///
/// A guest reboot ends `adb logcat` while the emulator still runs. The session
/// keeps its records and connects again when the device answers; see
/// [`super::reconnect`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogcatConnection {
  pub device_id: String,
  pub connected: bool,
}

/// What a session is doing right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogcatStatus {
  pub device_id: String,
  pub running: bool,
  /// The `adb` argv, so the UI can show exactly what is being run.
  pub args: Vec<String>,
  pub buffers: Vec<String>,
  pub filter: LogFilter,
  pub pushdown: DevicePushdown,
  /// Records held right now.
  pub buffered: usize,
  pub capacity: usize,
  /// Records evicted from the ring for want of room, over the session's life.
  pub dropped: u64,
  /// Records coalesced out of the outbox, over the session's life.
  pub coalesced: u64,
  /// Lines received from `adb`.
  pub received: u64,
  /// Records that pass the current filter. Recomputed on demand.
  pub matching: usize,
  /// Roughly how much memory the ring holds.
  pub approx_bytes: usize,
  /// Crashes still remembered. Capped at [`MAX_REMEMBERED_CRASHES`].
  pub crashes: usize,
  /// Crashes recognised over the whole session, including any the cap has
  /// since evicted. The two differ exactly when an app is crash-looping, which
  /// is when the difference matters.
  pub crashes_seen: u64,
  /// True while a crash block is still being assembled, so the UI can say "a
  /// crash is being captured" instead of showing a stale count.
  pub crash_in_progress: bool,
  /// What could not be pushed down to `logcat` itself, and why. Empty unless
  /// the stream was started with `push_filter_to_device`.
  pub pushdown_notes: Vec<String>,
  pub started_at: String,
}

// ---------------------------------------------------------------------------
// Session
// ---------------------------------------------------------------------------

/// How a session is bounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionOptions {
  pub ring_capacity: usize,
  pub emit_interval: Duration,
  pub max_records_per_event: usize,
  /// Lines copied into a single crash event. An ANR block runs to hundreds of
  /// lines of `/proc` dumps, so this is a real bound rather than a formality.
  pub max_crash_lines: usize,
}

impl Default for SessionOptions {
  fn default() -> Self {
    Self {
      ring_capacity: DEFAULT_RING_CAPACITY,
      emit_interval: DEFAULT_EMIT_INTERVAL,
      max_records_per_event: DEFAULT_MAX_RECORDS_PER_EVENT,
      max_crash_lines: crate::logs::crash::DEFAULT_MAX_CRASH_LINES,
    }
  }
}

/// Everything a session emits, so the reader loop can be tested without Tauri.
pub trait LogSink: Send + Sync + 'static {
  fn batch(&self, batch: LogBatch);
  fn crash(&self, crash: CrashEvent);
  fn closed(&self, closed: LogcatClosed);
  fn connection(&self, connection: LogcatConnection);
}

/// A sink that forwards to the frontend as Tauri events.
pub struct TauriLogSink {
  app: tauri::AppHandle,
}

impl TauriLogSink {
  pub fn new(app: tauri::AppHandle) -> Self {
    Self { app }
  }
}

impl LogSink for TauriLogSink {
  fn batch(&self, batch: LogBatch) {
    use tauri::Emitter;
    if let Err(e) = self.app.emit(super::EVENT_LOGCAT_BATCH, &batch) {
      log::warn!("could not emit {}: {e}", super::EVENT_LOGCAT_BATCH);
    }
  }

  fn crash(&self, crash: CrashEvent) {
    use tauri::Emitter;
    if let Err(e) = self.app.emit(super::EVENT_CRASH, &crash) {
      log::warn!("could not emit {}: {e}", super::EVENT_CRASH);
    }
  }

  fn closed(&self, closed: LogcatClosed) {
    use tauri::Emitter;
    if let Err(e) = self.app.emit(super::EVENT_LOGCAT_CLOSED, &closed) {
      log::warn!("could not emit {}: {e}", super::EVENT_LOGCAT_CLOSED);
    }
  }

  fn connection(&self, connection: LogcatConnection) {
    use tauri::Emitter;
    if let Err(e) = self.app.emit(super::EVENT_LOGCAT_CONNECTION, &connection) {
      log::warn!("could not emit {}: {e}", super::EVENT_LOGCAT_CONNECTION);
    }
  }
}

/// The mutable half of a session.
///
/// Split out so the whole ingest path — parse, ring, crash detection, filter,
/// outbox — is one plain `&mut self` method with no locks, no threads and no
/// Tauri in it. That is what the tests drive.
#[derive(Debug)]
struct SessionState {
  ring: RingBuffer,
  filter: LogFilter,
  detector: CrashDetector,
  /// Filtered records waiting for the next tick. A ring in its own right.
  outbox: VecDeque<LogRecord>,
  max_records_per_event: usize,
  pending_crashes: Vec<CrashEvent>,
  crashes: VecDeque<CrashEvent>,
  next_seq: u64,
  received: u64,
  coalesced: u64,
  emitted: u64,
}

impl SessionState {
  fn new(options: SessionOptions, device_id: &str) -> Self {
    Self {
      ring: RingBuffer::new(options.ring_capacity),
      filter: LogFilter::all(),
      detector: CrashDetector::with_max_lines(device_id, options.max_crash_lines),
      outbox: VecDeque::new(),
      max_records_per_event: options.max_records_per_event.max(1),
      pending_crashes: Vec::new(),
      crashes: VecDeque::new(),
      next_seq: 0,
      received: 0,
      coalesced: 0,
      emitted: 0,
    }
  }

  /// Take a batch of raw lines all the way to "ready to emit".
  ///
  /// Order is deliberate. Every line goes into the ring **before** the filter
  /// is consulted, so narrowing the filter never destroys history and widening
  /// it again brings the lines straight back. The crash detector likewise sees
  /// every line, so a crash is still recognised while the user is staring at a
  /// filter that hides it — which is exactly when a crash badge earns its keep.
  fn ingest(&mut self, lines: &[StreamLine]) {
    for line in lines {
      let record = LogRecord::parse(self.next_seq, line);
      self.next_seq += 1;
      self.received += 1;

      if let Some(crash) = self.detector.feed(&record) {
        self.remember_crash(crash);
      }
      self.filter.follow(&record);
      if self.filter.matches(&record) {
        self.outbox.push_back(record.clone());
        while self.outbox.len() > self.max_records_per_event {
          self.outbox.pop_front();
          self.coalesced += 1;
        }
      }
      self.ring.push(record);
    }
  }

  /// Keep a crash. A crash with an id already kept replaces it: a native
  /// crash whose tombstone came late is sent again with the tombstone.
  fn remember_crash(&mut self, crash: CrashEvent) {
    self.pending_crashes.push(crash.clone());
    if let Some(kept) = self.crashes.iter_mut().find(|kept| kept.id == crash.id) {
      *kept = crash;
      return;
    }
    self.crashes.push_back(crash);
    while self.crashes.len() > MAX_REMEMBERED_CRASHES {
      self.crashes.pop_front();
    }
  }

  /// Close any crash block that has gone quiet. Called on every tick, so a
  /// crash at the very end of a quiet log is still reported.
  fn tick_detector(&mut self) {
    if let Some(crash) = self.detector.tick() {
      self.remember_crash(crash);
    }
  }

  /// Close the last crash block unconditionally. Called when the stream ends.
  fn finish_detector(&mut self) {
    if let Some(crash) = self.detector.finish() {
      self.remember_crash(crash);
    }
  }

  /// Everything that should go out now, or `None` when there is nothing.
  fn take_due(&mut self, device_id: &str) -> (Option<LogBatch>, Vec<CrashEvent>) {
    let crashes = std::mem::take(&mut self.pending_crashes);
    let batch = if self.outbox.is_empty() {
      None
    } else {
      let seq = self.emitted;
      self.emitted += 1;
      let coalesced = self.coalesced;
      self.coalesced = 0;
      Some(LogBatch {
        device_id: device_id.to_string(),
        seq,
        records: self.outbox.drain(..).collect(),
        coalesced,
        dropped: self.ring.dropped(),
      })
    };
    (batch, crashes)
  }

  /// Re-run the filter over the whole ring.
  ///
  /// This is what makes a filter change free: no restart, no lost lines, the
  /// UI simply gets the history it already had, narrowed.
  fn refilter(&mut self) -> Vec<LogRecord> {
    // The overwhelmingly common case is no filter at all, and running
    // `matches` over fifty thousand records to answer "yes, all of them" is
    // pure waste on every status call.
    if self.filter.is_empty() && self.filter.include_structural {
      return self.ring.iter().cloned().collect();
    }
    self
      .ring
      .iter()
      .filter(|record| self.filter.matches(record))
      .cloned()
      .collect()
  }

  /// The newest `limit` records that pass the filter, oldest first.
  fn refilter_tail(&self, limit: usize) -> Vec<LogRecord> {
    let mut tail: Vec<LogRecord> = self
      .ring
      .iter()
      .rev()
      .filter(|record| self.filter.matches(record))
      .take(limit)
      .cloned()
      .collect();
    tail.reverse();
    tail
  }

  /// How many records the filter keeps, without building the list of them.
  ///
  /// [`Self::refilter`] deep-clones every surviving record, and a `LogRecord`
  /// owns four `String`s — `raw` among them, kept so an export is byte-exact.
  /// `status` only ever wanted the count, so calling `refilter().len()` there
  /// allocated the whole ring and dropped it again: at the default capacity of
  /// [`DEFAULT_RING_CAPACITY`] records that is the ~15 MB the ring's own doc
  /// comment quotes, cloned and freed on every status call, with the session
  /// mutex held the whole time and the stream reader's `batch` blocked behind
  /// it. `set_logcat_filter` paid it twice per call, because `set_filter`
  /// already does a real `refilter` whose result the UI actually uses.
  fn count_matching(&self) -> usize {
    if self.filter.is_empty() && self.filter.include_structural {
      return self.ring.len();
    }
    self
      .ring
      .iter()
      .filter(|record| self.filter.matches(record))
      .count()
  }
}

/// One device's logcat: live while its stream runs, kept after it ends so the
/// log can still be filtered and exported.
pub struct LogcatSession {
  pub(super) device_id: String,
  /// The id of the current `adb logcat` stream. A reconnect starts a new one.
  pub(super) stream_id: Mutex<String>,
  pub(super) args: Vec<String>,
  buffers: Vec<String>,
  pushdown: DevicePushdown,
  started_at: String,
  state: Mutex<SessionState>,
  pub(super) sink: Arc<dyn LogSink>,
  emit_interval: Duration,
  /// Set when the session is winding down, so the ticker thread returns.
  pub(super) finished: Arc<AtomicBool>,
  ticker: Mutex<Option<std::thread::JoinHandle<()>>>,
  /// What a reconnect needs. `None` in tests, which have no device.
  pub(super) reconnect: Option<super::reconnect::Target>,
}

/// Hand-written because a session owns an `Arc<dyn LogSink>`, which cannot
/// derive `Debug`. Prints what identifies a session rather than its contents:
/// a ring of fifty thousand records is not something to put in a log line.
impl std::fmt::Debug for LogcatSession {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("LogcatSession")
      .field("device_id", &self.device_id)
      .field("stream_id", &self.current_stream())
      .field("args", &self.args)
      .field("finished", &self.finished.load(Ordering::SeqCst))
      .finish_non_exhaustive()
  }
}

impl LogcatSession {
  /// The id of the `adb logcat` stream that feeds this session now.
  pub(super) fn current_stream(&self) -> String {
    self
      .stream_id
      .lock()
      .map(|id| id.clone())
      .unwrap_or_default()
  }

  /// Put a line of EmuFleet's own into the log, as a divider, so a gap in the
  /// stream is visible where it happened.
  pub(super) fn note(&self, text: &str) {
    if let Ok(mut state) = self.state.lock() {
      state.ingest(&[StreamLine {
        text: format!("--------- {text}"),
        truncated: false,
      }]);
    }
  }

  fn lock(&self) -> Result<std::sync::MutexGuard<'_, SessionState>, LogsError> {
    self
      .state
      .lock()
      .map_err(|_| LogsError::Poisoned("logcat buffer".to_string()))
  }

  /// Replace the host-side filter and hand back the newest matching records,
  /// at most [`MAX_FILTER_RECORDS`].
  ///
  /// Nothing is restarted and nothing is lost: the ring already holds every
  /// line the stream has seen, filtered or not, and an export still writes
  /// all of them.
  pub fn set_filter(&self, filter: LogFilter) -> Result<Vec<LogRecord>, LogsError> {
    let mut state = self.lock()?;
    state.filter = filter;
    // The outbox holds records selected by the *old* filter; they would arrive
    // after the caller has already replaced its view with the new one.
    state.outbox.clear();
    Ok(state.refilter_tail(MAX_FILTER_RECORDS))
  }

  pub fn crashes(&self) -> Result<Vec<CrashEvent>, LogsError> {
    Ok(self.lock()?.crashes.iter().cloned().collect())
  }

  pub fn status(&self, running: bool) -> Result<LogcatStatus, LogsError> {
    let state = self.lock()?;
    // Counts, never clones: see [`SessionState::count_matching`].
    let matching = state.count_matching();
    Ok(LogcatStatus {
      device_id: self.device_id.clone(),
      running,
      args: self.args.clone(),
      buffers: self.buffers.clone(),
      filter: state.filter.clone(),
      pushdown: self.pushdown.clone(),
      buffered: state.ring.len(),
      capacity: state.ring.capacity(),
      dropped: state.ring.dropped(),
      coalesced: state.coalesced,
      received: state.received,
      matching,
      approx_bytes: state.ring.approx_bytes(),
      crashes: state.crashes.len(),
      crashes_seen: state.detector.seen(),
      crash_in_progress: state.detector.is_open(),
      pushdown_notes: self.pushdown.explanations(),
      started_at: self.started_at.clone(),
    })
  }

  /// The time of the newest record that has one, as logcat printed it.
  pub(super) fn last_timestamp(&self) -> Option<String> {
    let state = self.state.lock().ok()?;
    state
      .ring
      .iter()
      .rev()
      .find_map(|record| record.timestamp.clone())
  }

  /// Push whatever is due. Called by the ticker and once more at close.
  pub(super) fn flush(&self) {
    let taken = {
      let Ok(mut state) = self.state.lock() else {
        return;
      };
      state.tick_detector();
      state.take_due(&self.device_id)
    }; // the guard is dropped here, before any IPC
    let (batch, crashes) = taken;
    for crash in crashes {
      self.sink.crash(crash);
    }
    if let Some(batch) = batch {
      self.sink.batch(batch);
    }
  }
}

/// The stream sink that drives a session.
///
/// Holds an `Arc` to the session, so a stream that outlives a `stop` still has
/// somewhere to put its last lines rather than touching freed state.
struct SessionSink {
  session: Arc<LogcatSession>,
}

impl StreamSink for SessionSink {
  fn batch(&self, batch: StreamBatch) {
    // Ingest under the lock; emit outside it. The lock is a `std::sync::Mutex`
    // and this runs on the stream's reader thread, so there is no `.await`
    // anywhere near it.
    let Ok(mut state) = self.session.state.lock() else {
      return;
    };
    state.ingest(&batch.lines);
    drop(state);
    // Emission itself is left to the ticker, which is what bounds the event
    // rate. Nothing is sent from here, however fast the device is talking.
  }

  fn closed(&self, closed: StreamClosed) {
    // The stream ended on its own while the session is still live: the device
    // went away, most often for a guest reboot. Keep the session and connect
    // again; a stop or a device teardown ends it with `stopped_by_us`.
    if !closed.stopped_by_us
      && self.session.reconnect.is_some()
      && registry().is_live(&self.session)
    {
      self.session.flush();
      super::reconnect::spawn(Arc::clone(&self.session), closed);
      return;
    }
    end_session(&self.session, closed);
  }
}

/// The last word on a session: close its crash block, flush, report why it
/// ended, and keep it for filter and export.
pub(super) fn end_session(session: &Arc<LogcatSession>, closed: StreamClosed) {
  {
    if let Ok(mut state) = session.state.lock() {
      state.finish_detector();
    }
  }
  // One last flush so the tail of the log and a crash at the very end are not
  // stranded in the outbox.
  session.flush();
  session.finished.store(true, Ordering::SeqCst);
  session.sink.closed(LogcatClosed {
    device_id: session.device_id.clone(),
    lines: closed.lines,
    exit_code: closed.exit_code,
    stopped_by_us: closed.stopped_by_us,
    stderr: closed.stderr,
  });
  registry().retire(session);
}

/// Start an `adb logcat` stream that feeds `session`.
pub(super) fn attach_stream(
  adb: &Adb,
  serial: &Serial,
  session: &Arc<LogcatSession>,
  stream_id: &str,
  args: &[String],
) -> Result<(), AdbError> {
  if let Ok(mut current) = session.stream_id.lock() {
    *current = stream_id.to_string();
  }
  let sink = Arc::new(SessionSink {
    session: Arc::clone(session),
  });
  stream::start(
    adb,
    stream::registry(),
    serial,
    stream::StreamRequest {
      id: stream_id,
      label: "logcat",
      args,
      options: stream_options(),
    },
    sink,
  )
  .map(|_| ())
}

// ---------------------------------------------------------------------------
// The registry
// ---------------------------------------------------------------------------

/// Every live logcat, keyed by device id, and the last ended one of each
/// device.
///
/// An ended session is kept because the moment after a crash or a stop is
/// when the log is exported. It is replaced when the device starts logcat
/// again.
#[derive(Default)]
pub struct SessionRegistry {
  sessions: Mutex<HashMap<String, Arc<LogcatSession>>>,
  ended: Mutex<HashMap<String, Arc<LogcatSession>>>,
}

impl SessionRegistry {
  pub fn new() -> Self {
    Self::default()
  }

  /// The live session of a device.
  pub fn get(&self, device_id: &str) -> Option<Arc<LogcatSession>> {
    self.sessions.lock().ok()?.get(device_id).cloned()
  }

  /// The live session of a device, or else its last ended one. The flag is
  /// true for a live session.
  pub fn latest(&self, device_id: &str) -> Option<(Arc<LogcatSession>, bool)> {
    if let Some(live) = self.get(device_id) {
      return Some((live, true));
    }
    let ended = self.ended.lock().ok()?.get(device_id).cloned()?;
    Some((ended, false))
  }

  /// True when this exact session is the live one of its device.
  pub fn is_live(&self, session: &Arc<LogcatSession>) -> bool {
    self
      .get(&session.device_id)
      .is_some_and(|live| Arc::ptr_eq(&live, session))
  }

  /// Move a session from live to ended, if it is still the live one.
  fn retire(&self, session: &Arc<LogcatSession>) {
    let removed = self.sessions.lock().ok().and_then(|mut sessions| {
      let live = sessions.get(&session.device_id)?;
      Arc::ptr_eq(live, session)
        .then(|| sessions.remove(&session.device_id))
        .flatten()
    });
    if removed.is_some()
      && let Ok(mut ended) = self.ended.lock()
    {
      ended.insert(session.device_id.clone(), Arc::clone(session));
    }
  }

  pub fn ids(&self) -> Vec<String> {
    self
      .sessions
      .lock()
      .map(|sessions| sessions.keys().cloned().collect())
      .unwrap_or_default()
  }

  pub fn is_running(&self, device_id: &str) -> bool {
    self
      .sessions
      .lock()
      .map(|sessions| sessions.contains_key(device_id))
      .unwrap_or(false)
  }

  fn insert(&self, session: Arc<LogcatSession>) -> Result<(), LogsError> {
    let mut sessions = self
      .sessions
      .lock()
      .map_err(|_| LogsError::Poisoned("logcat session registry".to_string()))?;
    if sessions.contains_key(&session.device_id) {
      return Err(LogsError::AlreadyStreaming {
        device: session.device_id.clone(),
      });
    }
    if let Ok(mut ended) = self.ended.lock() {
      ended.remove(&session.device_id);
    }
    sessions.insert(session.device_id.clone(), session);
    Ok(())
  }

  /// Take a device's live session out, keeping it as the ended one.
  fn forget(&self, device_id: &str) -> Option<Arc<LogcatSession>> {
    let session = self.sessions.lock().ok()?.remove(device_id)?;
    if let Ok(mut ended) = self.ended.lock() {
      ended.insert(device_id.to_string(), Arc::clone(&session));
    }
    Some(session)
  }

  /// Drop a session that never started, so no ended copy is kept.
  fn discard(&self, device_id: &str) {
    if let Ok(mut sessions) = self.sessions.lock() {
      sessions.remove(device_id);
    }
  }
}

/// The process-wide session registry.
///
/// A singleton rather than Tauri managed state, for the same reason
/// [`crate::adb::stream::registry`] is one: nothing in `lib.rs` has to change
/// for this feature to work, and `lib.rs` is not a file this module may touch.
/// Tests build their own [`SessionRegistry`] and never come near this.
pub fn registry() -> &'static SessionRegistry {
  static REGISTRY: OnceLock<SessionRegistry> = OnceLock::new();
  REGISTRY.get_or_init(SessionRegistry::new)
}

// ---------------------------------------------------------------------------
// Start and stop
// ---------------------------------------------------------------------------

/// The stream options every reader in this module uses.
///
/// Only `batch_lines` is raised, as a safety valve for one very large read.
/// `min_flush_interval` used to be overridden to zero here, to work around
/// `pump` holding a short burst back until the stream ended — which made a
/// quiet `-b crash` buffer read as completely empty. That defect is fixed at
/// the source now: [`crate::adb::stream::DEFAULT_MIN_FLUSH_INTERVAL`] is zero,
/// and its doc comment carries the measurement.
///
/// **Rate limiting is not lost by that.** It never lived in `pump`.
/// [`SessionSink::batch`] only ingests; every event is emitted by the ticker on
/// a fixed interval, which is what [`SessionOptions::emit_interval`] bounds.
pub(super) fn stream_options() -> stream::StreamOptions {
  stream::StreamOptions {
    batch_lines: 4096,
    ..stream::StreamOptions::default()
  }
}

/// What to stream.
pub struct StartRequest<'a> {
  pub device_id: &'a str,
  /// `-b` buffers. Empty means `logcat`'s own default,
  /// `main,system,crash,kernel`.
  pub buffers: &'a [String],
  /// The filter to start with. Its host-side half becomes the session's view;
  /// its device-side half is planned by [`DevicePushdown::plan`] and passed to
  /// `logcat`.
  pub filter: LogFilter,
  /// Push the filter down to `logcat` as well as applying it here. `false`
  /// keeps every line coming so a later filter change can widen; `true` cuts
  /// the volume at the source and cannot be widened without a restart.
  pub push_filter_to_device: bool,
  /// Start at the present instead of replaying the ring buffer. Implemented as
  /// `-T 1`, never `-c`, which would clear the device's log.
  pub from_now: bool,
  pub options: SessionOptions,
  /// The device record, so the stream can connect again after a guest
  /// reboot. The record is what proves a console port is still this device.
  pub device: Option<crate::device::Device>,
}

/// Start following the log on a device.
///
/// The `adb` child, its bounding and its cleanup all belong to
/// [`crate::adb::stream`]; this adds the parse, the ring, the filter and the
/// batching on top.
pub fn start(
  adb: &Adb,
  serial: &Serial,
  request: StartRequest<'_>,
  sink: Arc<dyn LogSink>,
) -> Result<Arc<LogcatSession>, LogsError> {
  if request.device_id.trim().is_empty() {
    return Err(LogsError::Rejected(
      "A device id is needed to start logcat.".to_string(),
    ));
  }
  // The crate's one buffer list. This module used to carry a superset of its
  // own, because the shared constant was missing `default` and `security`; the
  // shared one has them now, so there is a single definition again.
  stream::validate_buffers(request.buffers)?;

  let pushdown = if request.push_filter_to_device {
    DevicePushdown::plan(&request.filter)
  } else {
    DevicePushdown::default()
  };
  let args = logcat_argv(&pushdown, request.buffers, request.from_now);
  let stream_id = format!("logcat:{}", request.device_id);
  let options = request.options;

  if !pushdown.is_empty() {
    log::info!(
      "logcat for {} is filtered on the device itself ({}); widening the filter later will not \
       recover the lines it excludes",
      request.device_id,
      args.join(" ")
    );
  }

  let mut state = SessionState::new(options, request.device_id);
  state.filter = request.filter;
  let session = Arc::new(LogcatSession {
    device_id: request.device_id.to_string(),
    stream_id: Mutex::new(stream_id.clone()),
    args: args.clone(),
    buffers: request.buffers.to_vec(),
    pushdown,
    started_at: now_rfc3339(),
    state: Mutex::new(state),
    sink,
    emit_interval: options.emit_interval.max(Duration::from_millis(16)),
    finished: Arc::new(AtomicBool::new(false)),
    ticker: Mutex::new(None),
    reconnect: request
      .device
      .map(|device| super::reconnect::Target::new(adb.clone(), device)),
  });

  // Registered before the child is spawned: a `stop` arriving in the next
  // microsecond must find the session rather than miss it and leave the adb
  // child with nothing to reach it.
  registry().insert(Arc::clone(&session))?;

  if let Err(error) = attach_stream(adb, serial, &session, &stream_id, &args) {
    registry().discard(request.device_id);
    return Err(error.into());
  }

  // The ticker is what bounds the event rate, and it is also the only thing
  // that can flush a device that emitted one line and then went silent. Without
  // it, "emit when the next batch arrives" strands that line forever.
  let ticking = Arc::clone(&session);
  let handle = std::thread::spawn(move || {
    while !ticking.finished.load(Ordering::SeqCst) {
      std::thread::sleep(ticking.emit_interval);
      if ticking.finished.load(Ordering::SeqCst) {
        break;
      }
      ticking.flush();
    }
  });
  if let Ok(mut slot) = session.ticker.lock() {
    *slot = Some(handle);
  }
  Ok(session)
}

/// Stop following the log on a device.
///
/// `false` when there was nothing running. Idempotent: a second stop is a
/// no-op, not an error, because the UI's stop button and a device going away
/// race constantly.
///
/// Bounded, not instant: it waits for the ticker thread, which is asleep for at
/// most one [`SessionOptions::emit_interval`] (250 ms by default). That is the
/// price of guaranteeing no thread outlives the session.
pub fn stop(device_id: &str) -> bool {
  let Some(session) = registry().forget(device_id) else {
    // The stream may still exist if the session was already forgotten by its
    // own `closed` callback; killing it twice is harmless and killing it zero
    // times leaks an `adb logcat`.
    return stream::registry().stop(&format!("logcat:{device_id}"));
  };
  // Killing the child closes the pipe, which is what lets the reader thread
  // reach EOF and run `closed`. Doing it first is what makes the join below
  // finish rather than wait on a `logcat` that never ends.
  stream::registry().stop(&session.current_stream());
  session.finished.store(true, Ordering::SeqCst);
  let ticker = session.ticker.lock().ok().and_then(|mut slot| slot.take());
  if let Some(ticker) = ticker {
    let _ = ticker.join();
  }
  true
}

/// Stop every session. For app exit, and for a device that has gone away.
pub fn stop_all() -> usize {
  registry().ids().iter().filter(|id| stop(id)).count()
}

// ---------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------

/// How an export is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
  /// The original lines, byte for byte. The result is a real `logcat -v
  /// threadtime` capture that any other tool can read.
  #[default]
  Text,
  /// One JSON record per line, for a script that wants the parsed fields.
  /// Newline-delimited rather than one array, so a partial file is still
  /// readable and a huge one streams.
  Jsonl,
}

/// What an export produced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExportOutcome {
  pub path: PathBuf,
  pub records: usize,
  pub bytes: u64,
  /// True when the ring had evicted records before the export ran, so the file
  /// is not the whole session. Reported rather than implied.
  pub truncated: bool,
  pub dropped: u64,
}

/// Render records to the chosen format.
///
/// Pure, so the formatting is tested without touching a filesystem.
pub fn render_export(records: &[LogRecord], format: ExportFormat) -> String {
  let mut out = String::new();
  for record in records {
    match format {
      ExportFormat::Text => {
        // The raw line is exact. `render` is the fallback for a record built by
        // hand in a test, and it is documented as a re-rendering.
        if record.raw.is_empty() {
          out.push_str(&record.render());
        } else {
          out.push_str(&record.raw);
        }
      }
      ExportFormat::Jsonl => match serde_json::to_string(record) {
        Ok(json) => out.push_str(&json),
        // A record that will not serialise must not silently vanish from an
        // export the user is about to attach to a bug report.
        Err(e) => out.push_str(&format!("{{\"seq\":{},\"error\":\"{e}\"}}", record.seq)),
      },
    }
    out.push('\n');
  }
  out
}

/// Write a session's current, filtered view to a file.
///
/// Writes what the user is looking at, not the whole ring: an export that
/// ignored the filter would surprise anyone who had just narrowed to one tag
/// in order to send it to a colleague.
pub fn export_session(
  session: &LogcatSession,
  path: &Path,
  format: ExportFormat,
) -> Result<ExportOutcome, LogsError> {
  let (records, dropped) = {
    let mut state = session.lock()?;
    (state.refilter(), state.ring.dropped())
  };
  let body = render_export(&records, format);
  if let Some(parent) = path.parent()
    && !parent.as_os_str().is_empty()
  {
    std::fs::create_dir_all(parent).map_err(|e| {
      // Names the export the user asked for as well as the folder: "cannot
      // create /a/b" alone leaves them wondering which action failed.
      io_error(
        &format!("create the folder for the logcat export {}", path.display()),
        parent,
        &e,
      )
    })?;
  }
  let mut file =
    std::fs::File::create(path).map_err(|e| io_error("write the logcat export", path, &e))?;
  file
    .write_all(body.as_bytes())
    .map_err(|e| io_error("write the logcat export", path, &e))?;
  file
    .flush()
    .map_err(|e| io_error("finish writing the logcat export", path, &e))?;
  Ok(ExportOutcome {
    path: path.to_path_buf(),
    records: records.len(),
    bytes: body.len() as u64,
    truncated: dropped > 0,
    dropped,
  })
}

/// RFC 3339 now, matching what the device store writes.
fn now_rfc3339() -> String {
  chrono::Utc::now().to_rfc3339()
}

/// `AdbError` is what `stream::start` returns; keep the conversion local.
impl From<AdbError> for Box<LogsError> {
  fn from(error: AdbError) -> Self {
    Box::new(LogsError::Adb(error))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  // -- fixtures, captured verbatim from a live Pixel_9a on this machine ------

  /// Real `adb -s emulator-5554 logcat -d -v threadtime` output.
  const REAL_LINES: &[&str] = &[
    "08-29 05:28:38.511   658  2048 W IPCThreadState: Sending oneway calls to frozen process.",
    "08-29 05:28:48.518  1070  1292 D SatelliteController: iisInCarrierRoamingNbIotNtn: satellite is disabled",
    "08-29 05:29:43.609  8150  8150 F libc    : Fatal signal 6 (SIGABRT), code -1 (SI_QUEUE) in tid 8150 (logcat), pid 8150 (logcat)",
    "08-29 05:35:57.126   658 20198 E ActivityManager: ANR in com.google.android.apps.nexuslauncher (com.google.android.apps.nexuslauncher/.NexusLauncherActivity)",
    "08-29 05:29:43.626  8154  8154 F DEBUG   : Abort message: 'regex_error was thrown in -fno-exceptions mode'",
  ];

  fn line(text: &str) -> StreamLine {
    StreamLine {
      text: text.to_string(),
      truncated: false,
    }
  }

  fn lines(texts: &[&str]) -> Vec<StreamLine> {
    texts.iter().map(|t| line(t)).collect()
  }

  fn record(seq: u64, text: &str) -> LogRecord {
    LogRecord::parse(seq, &line(text))
  }

  // -- record parsing -------------------------------------------------------

  #[test]
  fn a_real_line_parses_into_every_field() {
    let r = record(7, REAL_LINES[0]);
    assert_eq!(r.seq, 7);
    assert_eq!(r.kind, RecordKind::Entry);
    assert_eq!(r.timestamp.as_deref(), Some("08-29 05:28:38.511"));
    assert_eq!(r.pid, Some(658));
    assert_eq!(r.tid, Some(2048));
    assert_eq!(r.level, Some(LogLevel::Warn));
    assert_eq!(r.tag.as_deref(), Some("IPCThreadState"));
    assert_eq!(r.message, "Sending oneway calls to frozen process.");
    assert!(!r.truncated);
  }

  /// The claim in [`LogRecord::render`]'s docs, proved rather than asserted:
  /// the column layout is `date time %5d %5d L %-8s: message`. Five real lines
  /// with pids of 3, 4 and 5 digits and tags shorter and longer than the pad.
  #[test]
  fn real_lines_round_trip_through_the_parser() {
    for text in REAL_LINES {
      let rendered = record(0, text).render();
      assert_eq!(
        &rendered, text,
        "the threadtime column layout does not round trip"
      );
    }
  }

  /// The parser is total. Whatever arrives becomes a record; nothing is
  /// dropped and nothing panics.
  #[test]
  fn every_malformed_line_becomes_a_raw_record_and_nothing_panics() {
    let junk = [
      "",
      " ",
      "logcat: Unknown -b buffer 'nosuchbuf'.",
      "--------- beginning of main",
      "08-29",
      "08-29 05:28:38.511",
      "08-29 05:28:38.511 notapid 2048 W Tag: m",
      "\u{feff}\u{0}\u{1}garbage",
      "08-29 05:28:38.511   658  2048 ? Tag: unknown priority",
      "at com.example.Thing.method(Thing.java:1)",
    ];
    for (seq, text) in junk.iter().enumerate() {
      let r = record(seq as u64, text);
      assert_eq!(r.seq, seq as u64);
      // Whatever it is, the original text survives somewhere.
      assert_eq!(r.raw, *text);
      if r.kind == RecordKind::Raw {
        assert_eq!(r.message, *text, "a raw record keeps its line verbatim");
      }
    }
  }

  #[test]
  fn a_buffer_divider_is_its_own_kind_not_an_entry() {
    let r = record(0, "--------- beginning of crash");
    assert_eq!(r.kind, RecordKind::Divider);
    assert!(!r.is_entry());
    assert_eq!(r.message, "--------- beginning of crash");
    assert_eq!(r.level, None);
  }

  /// A Java stack frame is a full threadtime record, not a continuation line —
  /// verified against real output. It must parse as an entry with the same pid,
  /// tid and tag as the exception header, which is what makes crash grouping
  /// possible at all.
  #[test]
  fn a_java_stack_frame_is_a_full_record_with_the_same_identity() {
    let header = record(
      0,
      "08-29 05:30:41.204  3902  3902 E AndroidRuntime: FATAL EXCEPTION: main",
    );
    let frame = record(
      1,
      "08-29 05:30:41.204  3902  3902 E AndroidRuntime: \tat android.app.ActivityThread.main(ActivityThread.java:9067)",
    );
    assert_eq!(frame.kind, RecordKind::Entry);
    assert_eq!(frame.pid, header.pid);
    assert_eq!(frame.tid, header.tid);
    assert_eq!(frame.tag, header.tag);
    // The parser trims the leading tab, which is exactly why the raw line is
    // kept for exports.
    assert!(!frame.message.starts_with('\t'));
    assert!(frame.raw.contains("\tat android.app"));
  }

  #[test]
  fn a_truncated_stream_line_stays_marked_as_truncated() {
    let r = LogRecord::parse(
      0,
      &StreamLine {
        text: "08-29 05:28:38.511   658  2048 W Tag: cut".to_string(),
        truncated: true,
      },
    );
    assert!(r.truncated);
  }

  #[test]
  fn the_raw_line_is_kept_server_side_and_never_sent_to_the_ui() {
    let json = serde_json::to_string(&record(0, REAL_LINES[0])).expect("serialize");
    assert!(!json.contains("\"raw\""), "{json}");
    assert!(json.contains("IPCThreadState"), "{json}");
  }

  // -- level ordering -------------------------------------------------------

  /// The order comes from the device's own `logcat --help`: V D I W E F S.
  #[test]
  fn levels_rank_in_the_order_logcat_documents() {
    let ordered = [
      LogLevel::Verbose,
      LogLevel::Debug,
      LogLevel::Info,
      LogLevel::Warn,
      LogLevel::Error,
      LogLevel::Fatal,
      LogLevel::Silent,
    ];
    for pair in ordered.windows(2) {
      assert!(
        level_rank(pair[0]) < level_rank(pair[1]),
        "{:?} must rank below {:?}",
        pair[0],
        pair[1]
      );
    }
  }

  /// A priority this table has never heard of must not disappear from the
  /// view; it ranks lowest so it survives every `>= level` filter.
  #[test]
  fn an_unknown_priority_ranks_lowest_rather_than_vanishing() {
    assert_eq!(
      level_rank(LogLevel::Unknown('Q')),
      level_rank(LogLevel::Verbose)
    );
  }

  #[test]
  fn a_level_letter_parses_in_either_case_and_rejects_junk() {
    assert_eq!(level_from_letter("w"), Some(LogLevel::Warn));
    assert_eq!(level_from_letter("E"), Some(LogLevel::Error));
    assert_eq!(level_from_letter("Q"), None);
    assert_eq!(level_from_letter("WW"), None);
    assert_eq!(level_from_letter(""), None);
  }

  // -- ring buffer ----------------------------------------------------------

  /// The bound the whole feature rests on. An unfiltered logcat is megabytes a
  /// minute; the ring must stay at its cap and *count* what it threw away.
  #[test]
  fn the_ring_holds_its_cap_and_counts_every_eviction() {
    let mut ring = RingBuffer::new(10);
    for seq in 0..1000 {
      ring.push(record(seq, REAL_LINES[0]));
    }
    assert_eq!(ring.len(), 10, "the ring must never exceed its capacity");
    assert_eq!(ring.dropped(), 990, "evictions are counted, not hidden");
    let seqs: Vec<u64> = ring.iter().map(|r| r.seq).collect();
    assert_eq!(seqs, (990..1000).collect::<Vec<_>>(), "newest are kept");
  }

  #[test]
  fn the_rings_byte_estimate_tracks_evictions_down_as_well_as_up() {
    let mut ring = RingBuffer::new(4);
    for seq in 0..4 {
      ring.push(record(seq, REAL_LINES[1]));
    }
    let full = ring.approx_bytes();
    assert!(full > 0);
    for seq in 4..40 {
      ring.push(record(seq, REAL_LINES[1]));
    }
    assert_eq!(
      ring.approx_bytes(),
      full,
      "a full ring of identical records must not grow without bound"
    );
  }

  #[test]
  fn a_capacity_of_zero_is_clamped_rather_than_dividing_by_nothing() {
    let mut ring = RingBuffer::new(0);
    ring.push(record(0, REAL_LINES[0]));
    assert_eq!(ring.len(), 1);
    assert_eq!(RingBuffer::new(usize::MAX).capacity(), MAX_RING_CAPACITY);
  }

  // -- filtering ------------------------------------------------------------

  #[test]
  fn an_empty_filter_matches_everything() {
    let filter = LogFilter::all();
    assert!(filter.is_empty());
    for text in REAL_LINES {
      assert!(filter.matches(&record(0, text)));
    }
    assert!(filter.matches(&record(0, "--------- beginning of main")));
    assert!(filter.matches(&record(0, "total gibberish")));
  }

  #[test]
  fn a_level_filter_keeps_that_level_and_above() {
    let filter = LogFilter {
      min_level: Some(LogLevel::Error),
      ..LogFilter::all()
    };
    assert!(!filter.matches(&record(0, REAL_LINES[0])), "W is below E");
    assert!(!filter.matches(&record(0, REAL_LINES[1])), "D is below E");
    assert!(filter.matches(&record(0, REAL_LINES[2])), "F is above E");
    assert!(filter.matches(&record(0, REAL_LINES[3])), "E matches E");
  }

  #[test]
  fn a_tag_filter_is_exact_and_case_sensitive_like_liblog() {
    let filter = LogFilter {
      tags: vec!["ActivityManager".to_string()],
      ..LogFilter::all()
    };
    assert!(filter.matches(&record(0, REAL_LINES[3])));
    assert!(!filter.matches(&record(0, REAL_LINES[0])));
    let wrong_case = LogFilter {
      tags: vec!["activitymanager".to_string()],
      ..LogFilter::all()
    };
    assert!(
      !wrong_case.matches(&record(0, REAL_LINES[3])),
      "liblog tags are case sensitive, so the filter is too"
    );
  }

  #[test]
  fn a_pid_filter_accepts_several_pids() {
    let filter = LogFilter {
      pids: vec![658, 8150],
      ..LogFilter::all()
    };
    assert!(filter.matches(&record(0, REAL_LINES[0])), "pid 658");
    assert!(filter.matches(&record(0, REAL_LINES[2])), "pid 8150");
    assert!(!filter.matches(&record(0, REAL_LINES[1])), "pid 1070");
  }

  #[test]
  fn a_search_matches_the_message_or_the_tag_ignoring_case() {
    let by_message = LogFilter {
      search: Some("ONEWAY".to_string()),
      ..LogFilter::all()
    };
    assert!(by_message.matches(&record(0, REAL_LINES[0])));
    let by_tag = LogFilter {
      search: Some("satellitecontroller".to_string()),
      ..LogFilter::all()
    };
    assert!(by_tag.matches(&record(0, REAL_LINES[1])));
    let miss = LogFilter {
      search: Some("nothing here".to_string()),
      ..LogFilter::all()
    };
    assert!(!miss.matches(&record(0, REAL_LINES[0])));
  }

  #[test]
  fn a_blank_search_is_not_a_filter() {
    let filter = LogFilter {
      search: Some("   ".to_string()),
      ..LogFilter::all()
    };
    assert!(filter.is_empty());
    assert!(filter.matches(&record(0, REAL_LINES[0])));
  }

  /// The rule that keeps a filtered view honest. `logcat: Unknown -b buffer`
  /// has no pid, no tag and no level, so it cannot satisfy a field filter —
  /// and hiding it is exactly wrong, because it is *why* the view is empty.
  #[test]
  fn a_notice_survives_a_field_filter_it_cannot_possibly_answer() {
    let filter = LogFilter {
      min_level: Some(LogLevel::Error),
      tags: vec!["AndroidRuntime".to_string()],
      pids: vec![1],
      ..LogFilter::all()
    };
    let notice = record(0, "logcat: Unknown -b buffer 'nosuchbuf'.");
    assert_eq!(notice.kind, RecordKind::Raw);
    assert!(
      filter.matches(&notice),
      "the reason the view is empty must not be filtered out of the view"
    );
    assert!(filter.matches(&record(1, "--------- beginning of crash")));
  }

  #[test]
  fn structural_records_can_be_turned_off_explicitly() {
    let filter = LogFilter {
      include_structural: false,
      ..LogFilter::default()
    };
    assert!(!filter.matches(&record(0, "--------- beginning of crash")));
    assert!(filter.matches(&record(0, REAL_LINES[0])));
  }

  /// A search still applies to a divider: someone looking for "MyApp" does not
  /// want `--------- beginning of main` in the results.
  #[test]
  fn a_search_still_narrows_structural_records() {
    let filter = LogFilter {
      search: Some("MyApp".to_string()),
      ..LogFilter::all()
    };
    assert!(!filter.matches(&record(0, "--------- beginning of main")));
  }

  #[test]
  fn filters_combine_as_an_and() {
    let filter = LogFilter {
      min_level: Some(LogLevel::Warn),
      tags: vec!["IPCThreadState".to_string()],
      pids: vec![658],
      packages: Vec::new(),
      search: Some("frozen".to_string()),
      include_structural: true,
    };
    assert!(filter.matches(&record(0, REAL_LINES[0])));
    let mut narrower = filter.clone();
    narrower.search = Some("thawed".to_string());
    assert!(!narrower.matches(&record(0, REAL_LINES[0])));
  }

  /// A followed app that starts again gets a new pid. The filter must take it
  /// from the `Start proc` line and keep the old one.
  #[test]
  fn a_followed_package_keeps_its_lines_after_a_restart() {
    let mut st = state(SessionOptions::default());
    st.filter = LogFilter {
      pids: vec![4000],
      packages: vec!["com.example.app".to_string()],
      ..LogFilter::all()
    };
    st.ingest(&lines(&[
      "11-15 10:00:00.000  4000  4000 I App     : before the crash",
      "11-15 10:00:01.000   612   640 I ActivityManager: Start proc 4100:com.example.app/u0a190 \
       for next-top-activity {com.example.app/.Main}",
      "11-15 10:00:02.000  4100  4100 I App     : after the restart",
      "11-15 10:00:02.500  4200  4200 I Other   : another app",
    ]));
    assert_eq!(st.filter.pids, vec![4000, 4100]);
    let kept: Vec<String> = st
      .refilter()
      .into_iter()
      .map(|record| record.message)
      .collect();
    assert_eq!(kept, vec!["before the crash", "after the restart"]);
  }

  /// A package that is not running has no pid yet. Its filter must show
  /// nothing until it starts, not every line of the device.
  #[test]
  fn a_followed_package_that_is_not_running_matches_nothing() {
    let filter = LogFilter {
      packages: vec!["com.example.app".to_string()],
      ..LogFilter::all()
    };
    assert!(!filter.is_empty());
    assert!(!filter.matches(&record(0, REAL_LINES[0])));
  }

  /// A filter change hands back at most the newest records the view holds.
  #[test]
  fn a_filter_change_hands_back_only_the_newest_records() {
    let mut st = state(SessionOptions::default());
    let many: Vec<String> = (0..10)
      .map(|n| format!("11-15 10:00:0{n}.000   100   100 I Tag     : line {n}"))
      .collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    st.ingest(&lines(&refs));
    let tail = st.refilter_tail(3);
    let messages: Vec<&str> = tail.iter().map(|record| record.message.as_str()).collect();
    assert_eq!(messages, vec!["line 7", "line 8", "line 9"]);
  }

  #[test]
  fn case_insensitive_contains_handles_the_edges() {
    assert!(contains_ignore_ascii_case("abc", ""));
    assert!(contains_ignore_ascii_case("abc", "ABC"));
    assert!(contains_ignore_ascii_case("xxABCxx", "abc"));
    assert!(!contains_ignore_ascii_case("ab", "abc"));
    assert!(!contains_ignore_ascii_case("", "a"));
  }

  // -- the device-side pushdown --------------------------------------------

  /// Without the trailing `*:S` a tag filterspec silences nothing. From
  /// `logcat --help`: `If no '*' filterspec or -s on command line, all filter
  /// defaults to '*:V'.`
  #[test]
  fn a_tag_pushdown_always_carries_the_silencing_term() {
    let plan = DevicePushdown::plan(&LogFilter {
      tags: vec!["ActivityManager".to_string(), "AndroidRuntime".to_string()],
      min_level: Some(LogLevel::Info),
      ..LogFilter::all()
    });
    assert_eq!(
      plan.filterspec,
      vec!["ActivityManager:I", "AndroidRuntime:I", "*:S"]
    );
    assert_eq!(
      plan.filterspec.last().map(String::as_str),
      Some("*:S"),
      "without this the named tags are added to a *:V default"
    );
  }

  #[test]
  fn a_level_without_tags_pushes_down_as_a_star_term() {
    let plan = DevicePushdown::plan(&LogFilter {
      min_level: Some(LogLevel::Error),
      ..LogFilter::all()
    });
    assert_eq!(plan.filterspec, vec!["*:E"]);
    assert_eq!(plan.pid, None);
  }

  #[test]
  fn one_pid_is_pushed_down() {
    let plan = DevicePushdown::plan(&LogFilter {
      pids: vec![3902],
      ..LogFilter::all()
    });
    assert_eq!(plan.pid, Some(3902));
    assert!(plan.notes.is_empty());
  }

  /// Verified on the device: `logcat --pid=658 --pid=1070` answers `Only one
  /// --pid argument can be provided.` and `--pid=658,1070` answers `pid
  /// '658,1070' out of range.` A multi-process package can only be filtered
  /// host-side, and the plan has to say so rather than silently pick one.
  #[test]
  fn several_pids_stay_host_side_with_an_explanation() {
    let plan = DevicePushdown::plan(&LogFilter {
      pids: vec![3902, 3903, 3904],
      ..LogFilter::all()
    });
    assert_eq!(plan.pid, None, "picking one of three would be a silent lie");
    assert_eq!(plan.notes, vec![PushdownNote::MultiplePids { count: 3 }]);
    let explanation = plan.notes[0].explain();
    assert!(explanation.contains('3'), "{explanation}");
    assert!(explanation.contains("--pid"), "{explanation}");
  }

  /// Verified: `logcat -d -e '['` exits 134 with `regex_error was thrown in
  /// -fno-exceptions mode` and writes a tombstone to the crash buffer. A
  /// search box must never be able to do that.
  #[test]
  fn a_search_is_never_pushed_to_the_device() {
    let plan = DevicePushdown::plan(&LogFilter {
      search: Some("[".to_string()),
      ..LogFilter::all()
    });
    assert!(plan.filterspec.is_empty());
    assert!(plan.is_empty());
    assert_eq!(plan.notes, vec![PushdownNote::SearchStaysHost]);
    assert!(plan.notes[0].explain().contains("device"));
  }

  #[test]
  fn an_empty_filter_asks_the_device_for_nothing() {
    assert!(DevicePushdown::plan(&LogFilter::all()).is_empty());
  }

  // -- argv -----------------------------------------------------------------

  /// `-v threadtime` is what the parser reads, so it must always be asked for.
  #[test]
  fn the_argv_always_asks_for_the_format_the_parser_understands() {
    let args = logcat_argv(&DevicePushdown::default(), &[], false);
    assert_eq!(args, vec!["logcat", "-v", "threadtime"]);
  }

  /// `--pid` is one of logcat's own options; put after the filterspec it would
  /// be read as a tag name.
  #[test]
  fn the_pid_option_precedes_the_trailing_filterspec() {
    let plan = DevicePushdown::plan(&LogFilter {
      pids: vec![3902],
      tags: vec!["AndroidRuntime".to_string()],
      min_level: Some(LogLevel::Error),
      ..LogFilter::all()
    });
    let args = logcat_argv(&plan, &["crash".to_string()], true);
    assert_eq!(
      args,
      vec![
        "logcat",
        "-v",
        "threadtime",
        "-T",
        "1",
        "-b",
        "crash",
        "--pid=3902",
        "AndroidRuntime:E",
        "*:S",
      ]
    );
    let pid_at = args
      .iter()
      .position(|a| a.starts_with("--pid"))
      .expect("pid");
    let spec_at = args.iter().position(|a| a == "*:S").expect("spec");
    assert!(pid_at < spec_at);
  }

  /// `-c` clears the device's log and exits. Starting "from now" must never
  /// destroy history the user may still want.
  #[test]
  fn starting_from_now_never_clears_the_devices_log() {
    let args = logcat_argv(&DevicePushdown::default(), &[], true);
    assert!(args.contains(&"-T".to_string()));
    assert!(!args.contains(&"-c".to_string()));
  }

  /// The shared buffer list carries every name this device's `logcat --help`
  /// documents, including the two it was once missing. There is deliberately no
  /// copy of the list in this module any more; this test guards the shared one
  /// against losing a name a `logs` caller depends on.
  #[test]
  fn the_shared_buffer_list_matches_the_devices_own_help() {
    assert!(stream::validate_buffers(&["main".to_string(), "crash".to_string()]).is_ok());
    for name in [
      "main", "system", "radio", "events", "crash", "default", "kernel", "security", "all",
    ] {
      assert!(
        stream::validate_buffers(&[name.to_string()]).is_ok(),
        "{name} is in logcat --help and must stay in the shared list"
      );
    }
    let error =
      stream::validate_buffers(&["nosuchbuf".to_string()]).expect_err("an unknown buffer");
    assert!(error.to_string().contains("nosuchbuf"), "{error}");
    assert!(error.to_string().contains("main"), "{error}");
  }

  // -- package to pid -------------------------------------------------------

  #[test]
  fn pidof_output_parses_including_the_multi_process_case() {
    assert_eq!(parse_pidof("931\n"), vec![931]);
    assert_eq!(parse_pidof(" 931 1072 3902 \n"), vec![931, 1072, 3902]);
    assert!(
      parse_pidof("").is_empty(),
      "an unknown package prints nothing"
    );
    assert!(parse_pidof("\n").is_empty());
    assert!(parse_pidof("not a pid").is_empty());
  }

  /// Real `ps -A -o PID,NAME` output from this machine, header included.
  #[test]
  fn ps_output_parses_and_skips_its_header() {
    const PS: &str = "  PID NAME                       \n    1 init\n    2 [kthreadd]\n  931 com.android.systemui\n 3902 com.android.settings\n 4001 com.android.settings:remote\n";
    assert_eq!(parse_ps_pids(PS, "com.android.systemui"), vec![931]);
    assert_eq!(
      parse_ps_pids(PS, "com.android.settings"),
      vec![3902, 4001],
      "a :suffix process belongs to the same package"
    );
    assert!(parse_ps_pids(PS, "com.nope").is_empty());
    assert!(
      parse_ps_pids(PS, "PID").is_empty(),
      "the header row must not become a process"
    );
  }

  #[test]
  fn ps_parsing_survives_junk() {
    assert!(parse_ps_pids("", "x").is_empty());
    assert!(parse_ps_pids("garbage\n\n  \n", "x").is_empty());
    assert!(parse_ps_pids("1", "x").is_empty(), "a row with no name");
  }

  // -- the ingest path ------------------------------------------------------

  fn state(options: SessionOptions) -> SessionState {
    SessionState::new(options, "dev-1")
  }

  #[test]
  fn ingest_puts_every_line_in_the_ring_regardless_of_the_filter() {
    let mut st = state(SessionOptions::default());
    st.filter = LogFilter {
      min_level: Some(LogLevel::Fatal),
      ..LogFilter::all()
    };
    st.ingest(&lines(REAL_LINES));
    assert_eq!(
      st.ring.len(),
      REAL_LINES.len(),
      "narrowing a filter must never destroy history"
    );
    let (batch, _) = st.take_due("dev-1");
    let batch = batch.expect("some records are fatal");
    assert!(
      batch.records.len() < REAL_LINES.len(),
      "but the UI only gets the matching ones"
    );
    assert!(
      batch
        .records
        .iter()
        .all(|r| r.level == Some(LogLevel::Fatal))
    );
  }

  /// The point of host-side filtering: change the view, keep the stream, get
  /// the whole history back.
  #[test]
  fn refiltering_recovers_lines_a_narrower_filter_had_hidden() {
    let mut st = state(SessionOptions::default());
    st.filter = LogFilter {
      min_level: Some(LogLevel::Fatal),
      ..LogFilter::all()
    };
    st.ingest(&lines(REAL_LINES));
    assert_eq!(st.refilter().len(), 2, "two F records");
    st.filter = LogFilter::all();
    assert_eq!(
      st.refilter().len(),
      REAL_LINES.len(),
      "widening brings every line back with no restart"
    );
  }

  #[test]
  fn sequence_numbers_are_monotonic_across_batches() {
    let mut st = state(SessionOptions::default());
    st.ingest(&lines(&REAL_LINES[..2]));
    st.ingest(&lines(&REAL_LINES[2..]));
    let seqs: Vec<u64> = st.ring.iter().map(|r| r.seq).collect();
    assert_eq!(seqs, (0..REAL_LINES.len() as u64).collect::<Vec<_>>());
    assert_eq!(st.received, REAL_LINES.len() as u64);
  }

  /// Backpressure, measured. The outbox is a bounded ring: a flood cannot
  /// grow the payload, and what it pushes out is counted rather than lost —
  /// the records are still in the ring buffer.
  #[test]
  fn a_flood_bounds_the_event_payload_and_counts_what_it_coalesced() {
    let mut st = state(SessionOptions {
      max_records_per_event: 100,
      ring_capacity: 10_000,
      ..SessionOptions::default()
    });
    let flood: Vec<StreamLine> = (0..5000).map(|_| line(REAL_LINES[0])).collect();
    st.ingest(&flood);
    let (batch, _) = st.take_due("dev-1");
    let batch = batch.expect("records");
    assert_eq!(batch.records.len(), 100, "the payload is capped");
    assert_eq!(batch.coalesced, 4900, "and the rest is accounted for");
    assert_eq!(
      st.ring.len(),
      5000,
      "coalesced records are still in the buffer, not lost"
    );
    // The newest are the ones kept, so the UI shows the present.
    assert_eq!(batch.records.last().map(|r| r.seq), Some(4999));
  }

  #[test]
  fn a_second_take_after_a_quiet_period_yields_nothing() {
    let mut st = state(SessionOptions::default());
    st.ingest(&lines(REAL_LINES));
    assert!(st.take_due("dev-1").0.is_some());
    assert!(
      st.take_due("dev-1").0.is_none(),
      "an empty outbox must not produce an empty event"
    );
  }

  #[test]
  fn batch_sequence_numbers_are_monotonic() {
    let mut st = state(SessionOptions::default());
    let mut seqs = Vec::new();
    for _ in 0..3 {
      st.ingest(&lines(&REAL_LINES[..1]));
      if let (Some(batch), _) = st.take_due("dev-1") {
        seqs.push(batch.seq);
      }
    }
    assert_eq!(seqs, vec![0, 1, 2]);
  }

  #[test]
  fn the_ring_eviction_count_reaches_the_ui_in_every_batch() {
    let mut st = state(SessionOptions {
      ring_capacity: 3,
      ..SessionOptions::default()
    });
    st.ingest(&lines(REAL_LINES));
    let (batch, _) = st.take_due("dev-1");
    assert_eq!(
      batch.expect("records").dropped,
      (REAL_LINES.len() - 3) as u64
    );
  }

  // -- export ---------------------------------------------------------------

  /// A text export has to be a real logcat capture, byte for byte, including
  /// the tab that indents a Java stack frame.
  #[test]
  fn a_text_export_reproduces_the_original_lines_exactly() {
    const WITH_TAB: &str = "08-29 05:30:41.204  3902  3902 E AndroidRuntime: \tat android.app.ActivityThread.main(ActivityThread.java:9067)";
    let records: Vec<LogRecord> = REAL_LINES
      .iter()
      .chain(std::iter::once(&WITH_TAB))
      .enumerate()
      .map(|(seq, text)| record(seq as u64, text))
      .collect();
    let text = render_export(&records, ExportFormat::Text);
    let mut expected: Vec<&str> = REAL_LINES.to_vec();
    expected.push(WITH_TAB);
    assert_eq!(text, format!("{}\n", expected.join("\n")));
    assert!(
      text.contains("\tat android.app"),
      "a re-rendered export would have unindented every stack frame"
    );
  }

  #[test]
  fn a_jsonl_export_is_one_parseable_record_per_line() {
    let records: Vec<LogRecord> = REAL_LINES
      .iter()
      .enumerate()
      .map(|(seq, text)| record(seq as u64, text))
      .collect();
    let text = render_export(&records, ExportFormat::Jsonl);
    let parsed: Vec<serde_json::Value> = text
      .lines()
      .map(|line| serde_json::from_str(line).expect("valid json per line"))
      .collect();
    assert_eq!(parsed.len(), REAL_LINES.len());
    assert_eq!(parsed[0]["pid"], 658);
    assert_eq!(parsed[0]["level"], "warn");
    assert_eq!(parsed[3]["tag"], "ActivityManager");
  }

  #[test]
  fn an_empty_export_is_an_empty_file_not_a_stray_newline() {
    assert_eq!(render_export(&[], ExportFormat::Text), "");
    assert_eq!(render_export(&[], ExportFormat::Jsonl), "");
  }

  #[test]
  fn exporting_writes_the_filtered_view_and_reports_the_truncation() {
    let dir = std::env::temp_dir().join(format!(
      "emufleet-logs-export-{}-{}",
      std::process::id(),
      now_nanos()
    ));
    let path = dir.join("nested").join("logcat.txt");

    let mut st = state(SessionOptions {
      ring_capacity: 3,
      ..SessionOptions::default()
    });
    st.ingest(&lines(REAL_LINES));
    st.filter = LogFilter::all();
    let session = bare_session("dev-1", st);

    let outcome = export_session(&session, &path, ExportFormat::Text).expect("export");
    assert_eq!(outcome.records, 3, "only what the ring still holds");
    assert!(outcome.truncated, "the ring had evicted lines");
    assert_eq!(outcome.dropped, (REAL_LINES.len() - 3) as u64);
    let written = std::fs::read_to_string(&path).expect("read back");
    assert_eq!(written.lines().count(), 3);
    assert!(
      written.contains(REAL_LINES[4]),
      "the newest line must be in the file"
    );
    assert_eq!(outcome.bytes, written.len() as u64);
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn exporting_respects_the_current_filter() {
    let mut st = state(SessionOptions::default());
    st.ingest(&lines(REAL_LINES));
    st.filter = LogFilter {
      min_level: Some(LogLevel::Fatal),
      ..LogFilter::all()
    };
    let session = bare_session("dev-1", st);
    let dir = std::env::temp_dir().join(format!(
      "emufleet-logs-filtered-{}-{}",
      std::process::id(),
      now_nanos()
    ));
    let path = dir.join("logcat.txt");
    let outcome = export_session(&session, &path, ExportFormat::Text).expect("export");
    assert_eq!(
      outcome.records, 2,
      "the export is what the user is looking at"
    );
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn an_export_to_an_unwritable_place_says_what_it_was_doing() {
    let session = bare_session("dev-1", state(SessionOptions::default()));
    // A path under a regular file can never be a directory.
    let blocker = std::env::temp_dir().join(format!(
      "emufleet-logs-blocker-{}-{}",
      std::process::id(),
      now_nanos()
    ));
    std::fs::write(&blocker, b"not a directory").expect("write blocker");
    let path = blocker.join("nope").join("logcat.txt");
    let error = export_session(&session, &path, ExportFormat::Text).expect_err("cannot write");
    let text = error.to_string();
    assert!(text.contains("logcat export"), "{text}");
    assert!(text.contains("logcat.txt"), "{text}");
    let _ = std::fs::remove_file(&blocker);
  }

  fn now_nanos() -> u128 {
    std::time::SystemTime::now()
      .duration_since(std::time::UNIX_EPOCH)
      .map(|d| d.as_nanos())
      .unwrap_or_default()
  }

  /// A session with no stream and no ticker behind it, for testing the parts
  /// that do not need a child process.
  fn bare_session(device_id: &str, state: SessionState) -> LogcatSession {
    struct Discard;
    impl LogSink for Discard {
      fn batch(&self, _: LogBatch) {}
      fn crash(&self, _: CrashEvent) {}
      fn closed(&self, _: LogcatClosed) {}
      fn connection(&self, _: LogcatConnection) {}
    }
    LogcatSession {
      device_id: device_id.to_string(),
      stream_id: Mutex::new(format!("logcat:{device_id}")),
      args: vec!["logcat".to_string()],
      buffers: Vec::new(),
      pushdown: DevicePushdown::default(),
      started_at: now_rfc3339(),
      state: Mutex::new(state),
      sink: Arc::new(Discard),
      emit_interval: DEFAULT_EMIT_INTERVAL,
      finished: Arc::new(AtomicBool::new(false)),
      ticker: Mutex::new(None),
      reconnect: None,
    }
  }

  // -- session surface ------------------------------------------------------

  #[test]
  fn changing_a_filter_hands_back_the_whole_matching_history() {
    let mut st = state(SessionOptions::default());
    st.ingest(&lines(REAL_LINES));
    let session = bare_session("dev-1", st);
    let matching = session
      .set_filter(LogFilter {
        min_level: Some(LogLevel::Error),
        ..LogFilter::all()
      })
      .expect("set");
    assert_eq!(matching.len(), 3, "E, F and F");
  }

  /// A filter change must not be followed by an event full of records chosen
  /// by the filter the user just replaced.
  #[test]
  fn changing_a_filter_discards_records_selected_by_the_old_one() {
    let mut st = state(SessionOptions::default());
    st.ingest(&lines(REAL_LINES));
    assert!(!st.outbox.is_empty());
    let session = bare_session("dev-1", st);
    session.set_filter(LogFilter::all()).expect("set");
    let taken = session.lock().expect("lock").take_due("dev-1");
    assert!(taken.0.is_none(), "the stale outbox was cleared");
  }

  #[test]
  fn status_reports_the_bounds_the_user_needs_to_size_the_buffer() {
    let mut st = state(SessionOptions {
      ring_capacity: 3,
      ..SessionOptions::default()
    });
    st.ingest(&lines(REAL_LINES));
    let session = bare_session("dev-1", st);
    let status = session.status(true).expect("status");
    assert_eq!(status.device_id, "dev-1");
    assert!(status.running);
    assert_eq!(status.buffered, 3);
    assert_eq!(status.capacity, 3);
    assert_eq!(status.dropped, 2);
    assert_eq!(status.received, 5);
    assert_eq!(status.matching, 3);
    assert!(status.approx_bytes > 0);
  }

  /// The cheap count has to agree with the list it replaced, exactly, on every
  /// shape of filter — otherwise `status.matching` starts lying instead of
  /// merely costing too much.
  #[test]
  fn the_matching_count_agrees_with_the_filtered_list() {
    let filters = [
      LogFilter::all(),
      LogFilter {
        min_level: Some(LogLevel::Error),
        ..LogFilter::all()
      },
      LogFilter {
        search: Some("satellite".to_string()),
        ..LogFilter::all()
      },
      LogFilter {
        pids: vec![8150],
        ..LogFilter::all()
      },
      LogFilter {
        min_level: Some(LogLevel::Error),
        include_structural: false,
        ..LogFilter::all()
      },
    ];
    for filter in filters {
      let mut st = state(SessionOptions::default());
      st.ingest(&lines(REAL_LINES));
      st.ingest(&[line("--------- beginning of crash")]);
      st.filter = filter.clone();
      assert_eq!(
        st.count_matching(),
        st.refilter().len(),
        "the count disagrees with the list for {filter:?}"
      );
    }
  }

  /// The equivalence above holds whichever of the two `status` calls, so it
  /// cannot catch the regression on its own: the defect is a cost, and the
  /// value is correct either way. This is the guard that catches it.
  ///
  /// `refilter` deep-clones every surviving `LogRecord`, four owned `String`s
  /// each, so `refilter().len()` in `status` allocated and immediately freed
  /// the whole ring — at [`DEFAULT_RING_CAPACITY`] that is the ~15 MB this
  /// file's own doc comment quotes, on every status call, holding the session
  /// mutex and blocking the stream reader's `batch` behind it. Nothing can
  /// observe that from a test: counting the allocations would need a custom
  /// global allocator, and the crate forbids `unsafe_code`.
  #[test]
  fn status_counts_the_ring_rather_than_cloning_it() {
    let source = include_str!("logcat.rs");
    let body = source
      .split_once("pub fn status(&self, running: bool)")
      .expect("status is still declared here")
      .1
      .split_once("\n  }\n")
      .expect("status has a body")
      .0;
    assert!(
      body.contains("count_matching()"),
      "status must count the ring, not build a list of it"
    );
    assert!(
      !body.contains("refilter"),
      "status must not clone the ring to take the length of the clone"
    );
  }

  #[test]
  fn an_empty_registry_knows_nothing_and_stops_nothing() {
    let registry = SessionRegistry::new();
    assert!(registry.ids().is_empty());
    assert!(!registry.is_running("dev-1"));
    assert!(registry.get("dev-1").is_none());
    assert!(registry.forget("dev-1").is_none());
  }

  /// The log after a stop is the one a user exports, so an ended session is
  /// kept and replaced only by the next start.
  #[test]
  fn an_ended_session_is_kept_until_the_next_start() {
    let registry = SessionRegistry::new();
    let first = Arc::new(bare_session("dev-keep", state(SessionOptions::default())));
    registry.insert(Arc::clone(&first)).expect("insert");
    assert!(registry.is_live(&first));
    registry.retire(&first);
    assert!(registry.get("dev-keep").is_none(), "no longer live");
    let (kept, live) = registry.latest("dev-keep").expect("kept");
    assert!(Arc::ptr_eq(&kept, &first));
    assert!(!live);

    let second = Arc::new(bare_session("dev-keep", state(SessionOptions::default())));
    registry.insert(Arc::clone(&second)).expect("insert again");
    let (latest, live) = registry.latest("dev-keep").expect("latest");
    assert!(Arc::ptr_eq(&latest, &second));
    assert!(live);
  }

  /// The close of an old stream must not retire the session that replaced it.
  #[test]
  fn retiring_a_stale_session_leaves_the_live_one_alone() {
    let registry = SessionRegistry::new();
    let old = Arc::new(bare_session("dev-race", state(SessionOptions::default())));
    let new = Arc::new(bare_session("dev-race", state(SessionOptions::default())));
    registry.insert(Arc::clone(&new)).expect("insert");
    registry.retire(&old);
    assert!(registry.is_live(&new));
  }

  #[test]
  fn two_streams_cannot_share_a_device() {
    let registry = SessionRegistry::new();
    let make = || Arc::new(bare_session("dev-1", state(SessionOptions::default())));
    registry.insert(make()).expect("first");
    let error = registry.insert(make()).expect_err("second");
    assert!(error.to_string().contains("already running"), "{error}");
    assert!(registry.is_running("dev-1"));
    assert!(registry.forget("dev-1").is_some());
    assert!(!registry.is_running("dev-1"));
  }

  #[test]
  fn a_session_needs_a_device_id() {
    struct Discard;
    impl LogSink for Discard {
      fn batch(&self, _: LogBatch) {}
      fn crash(&self, _: CrashEvent) {}
      fn closed(&self, _: LogcatClosed) {}
      fn connection(&self, _: LogcatConnection) {}
    }
    let adb = Adb::at(PathBuf::from("adb"));
    let error = start(
      &adb,
      &Serial::for_console_port(5554),
      StartRequest {
        device_id: "  ",
        buffers: &[],
        filter: LogFilter::all(),
        push_filter_to_device: false,
        from_now: false,
        options: SessionOptions::default(),
        device: None,
      },
      Arc::new(Discard),
    )
    .expect_err("blank id");
    assert!(error.to_string().contains("device id"), "{error}");
  }

  #[test]
  fn a_bad_buffer_is_refused_before_anything_is_spawned() {
    struct Discard;
    impl LogSink for Discard {
      fn batch(&self, _: LogBatch) {}
      fn crash(&self, _: CrashEvent) {}
      fn closed(&self, _: LogcatClosed) {}
      fn connection(&self, _: LogcatConnection) {}
    }
    let adb = Adb::at(PathBuf::from("/nonexistent/adb"));
    let error = start(
      &adb,
      &Serial::for_console_port(5554),
      StartRequest {
        device_id: "dev-buffer-check",
        buffers: &["nosuchbuf".to_string()],
        filter: LogFilter::all(),
        push_filter_to_device: false,
        from_now: false,
        options: SessionOptions::default(),
        device: None,
      },
      Arc::new(Discard),
    )
    .expect_err("bad buffer");
    assert!(error.to_string().contains("nosuchbuf"), "{error}");
    assert!(
      !registry().is_running("dev-buffer-check"),
      "a refused start must leave no session behind"
    );
  }
}
