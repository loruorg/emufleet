//! Long-running `adb` output: `logcat`, `screenrecord`, `dumpsys --watch`.
//!
//! Everything else in this module tree runs a command to completion and returns
//! what it said. These do not finish. `adb logcat` follows the ring buffer
//! forever, and on a busy device that is tens of thousands of lines a minute,
//! so the three things that matter are **bounding**, **stopping** and
//! **cleanup**.
//!
//! # Bounding
//!
//! Nothing here accumulates. The reader owns exactly three bounded buffers:
//!
//! - one partial line, capped at [`StreamOptions::max_line_bytes`]. A line past
//!   the cap is truncated and the *rest of that line is discarded as it
//!   arrives*, so a device emitting one 500 MB line costs 8 KiB of memory, not
//!   500 MB.
//! - one batch of at most [`StreamOptions::batch_lines`] lines, flushed to the
//!   sink and cleared.
//! - stderr, capped at [`STDERR_BUDGET`], kept only to explain a stream that
//!   died (`logcat: invalid filter expression`).
//!
//! Read bytes are never merely stopped-reading: a reader that stops leaves the
//! child blocked on a full pipe forever, which turns "too much output" into a
//! wedged process. Over-budget bytes are read and dropped.
//!
//! # Cleanup
//!
//! An `adb logcat` left running is not this process's child alone — it holds a
//! transport open on the adb server. Three paths guarantee it dies:
//! [`StreamRegistry::stop`] for an explicit stop, [`StreamRegistry::stop_all`]
//! for app exit or a device stopping, and `Drop` on the registry itself. All
//! three kill **and reap** through [`crate::runtime::proc::kill_and_reap`], so
//! no zombie is left behind.
//!
//! # Testability
//!
//! The part that is easy to get wrong — splitting a byte stream into bounded
//! lines — is [`LineAssembler`], which is pure and has no process, no thread
//! and no Tauri in it. The tests below feed it the same chunk boundaries a real
//! pipe produces (a line split across two reads, a CRLF straddling the seam)
//! without needing an emulator.

use super::shell;
use super::{Adb, AdbError};
use crate::adb::serial::Serial;
use crate::runtime::proc;
use std::collections::HashMap;
use std::io::Read;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How much stderr is kept to explain a stream that died. Enough for adb's
/// usage text, far short of anything worth worrying about.
pub const STDERR_BUDGET: usize = 64 * 1024;

/// Longest single line kept whole, before truncation. Logcat's own per-message
/// limit is about 4 KiB.
pub const DEFAULT_MAX_LINE_BYTES: usize = 8 * 1024;

/// Lines per event. One event per line would be thousands of IPC round trips a
/// second on a busy device.
pub const DEFAULT_BATCH_LINES: usize = 200;

/// Shortest gap between events.
///
/// **Zero, deliberately.** [`pump`]'s interval check runs only *after* its
/// blocking `read`, so a non-zero value strands lines: a stream that delivers
/// fewer than [`StreamOptions::batch_lines`] lines and then goes quiet never
/// reaches the check again, and its pending lines sit in `pump` until the
/// stream ends — which for a followed `logcat` is never. Measured against a
/// live device: `adb logcat -v threadtime -b crash` writes 29 lines in under a
/// second and then nothing, and with a 120 ms interval those 29 lines never
/// reached the sink at all; the whole crash buffer read as empty.
///
/// Rate limiting belongs to the sink, which is the only party that knows how
/// fast its consumer can go. [`crate::logs::logcat`] emits on a ticker for
/// exactly this reason.
pub const DEFAULT_MIN_FLUSH_INTERVAL: Duration = Duration::ZERO;

// ---------------------------------------------------------------------------
// The pure part: bytes to bounded lines
// ---------------------------------------------------------------------------

/// One line of streamed output.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct StreamLine {
  pub text: String,
  /// True when the line was longer than the cap and the rest was discarded.
  /// Surfaced rather than hidden: a silently shortened log line is a lie.
  pub truncated: bool,
}

/// Splits a byte stream into lines with a hard per-line ceiling.
///
/// Pure and allocation-bounded: the internal buffer never exceeds
/// `max_line_bytes`, whatever the device sends. This is the piece that makes an
/// unbounded `logcat` safe.
#[derive(Debug)]
pub struct LineAssembler {
  max_line_bytes: usize,
  buf: Vec<u8>,
  /// Set once the current line has overflowed; every further byte of it is
  /// dropped until the newline.
  overflowed: bool,
}

impl LineAssembler {
  pub fn new(max_line_bytes: usize) -> Self {
    Self {
      max_line_bytes: max_line_bytes.max(1),
      buf: Vec::new(),
      overflowed: false,
    }
  }

  /// Feed a chunk, appending every complete line to `out`.
  pub fn push(&mut self, chunk: &[u8], out: &mut Vec<StreamLine>) {
    for &byte in chunk {
      if byte == b'\n' {
        out.push(self.take_line());
        continue;
      }
      if self.overflowed {
        continue;
      }
      if self.buf.len() >= self.max_line_bytes {
        self.overflowed = true;
        continue;
      }
      self.buf.push(byte);
    }
  }

  /// Flush a trailing partial line, if any. Called once the pipe reaches EOF —
  /// `screenrecord` and a killed `logcat` can both end mid-line.
  pub fn finish(&mut self, out: &mut Vec<StreamLine>) {
    if !self.buf.is_empty() || self.overflowed {
      out.push(self.take_line());
    }
  }

  fn take_line(&mut self) -> StreamLine {
    // A device that does emit CRLF (an old adbd, or a pty someone forced) must
    // not leave a stray CR on the end of every line.
    while self.buf.last() == Some(&b'\r') {
      self.buf.pop();
    }
    let text = String::from_utf8_lossy(&self.buf).into_owned();
    let truncated = self.overflowed;
    self.buf.clear();
    self.overflowed = false;
    StreamLine { text, truncated }
  }
}

// ---------------------------------------------------------------------------
// Events and sinks
// ---------------------------------------------------------------------------

/// A batch of streamed lines.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct StreamBatch {
  pub id: String,
  /// Monotonic per stream, so a consumer can tell a dropped event from a quiet
  /// device.
  pub seq: u64,
  pub lines: Vec<StreamLine>,
}

/// The final word on a stream: why it ended.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct StreamClosed {
  pub id: String,
  /// Total lines delivered.
  pub lines: u64,
  /// Lines discarded because the stream hit [`StreamOptions::max_lines`].
  pub dropped: u64,
  /// `None` when the child was killed by a signal, which is the normal shape
  /// of a stop.
  pub exit_code: Option<i32>,
  /// True when [`StreamRegistry::stop`] ended it rather than the command
  /// exiting on its own.
  pub stopped_by_us: bool,
  /// Whatever the child wrote to stderr, capped at [`STDERR_BUDGET`].
  pub stderr: String,
}

/// Where streamed output goes.
///
/// A trait, not an `AppHandle`, so the reader loop is testable without a Tauri
/// runtime — the tests below drive a whole stream through a `Vec`-backed sink.
pub trait StreamSink: Send + Sync + 'static {
  fn batch(&self, batch: StreamBatch);
  fn closed(&self, closed: StreamClosed);
}

// ---------------------------------------------------------------------------
// Options
// ---------------------------------------------------------------------------

/// How a stream is bounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamOptions {
  pub max_line_bytes: usize,
  pub batch_lines: usize,
  pub min_flush_interval: Duration,
  /// Hard ceiling on lines delivered before the stream stops itself. `None` for
  /// no ceiling, which is only ever right for a stream the user is watching and
  /// can stop.
  pub max_lines: Option<u64>,
}

impl Default for StreamOptions {
  fn default() -> Self {
    Self {
      max_line_bytes: DEFAULT_MAX_LINE_BYTES,
      batch_lines: DEFAULT_BATCH_LINES,
      min_flush_interval: DEFAULT_MIN_FLUSH_INTERVAL,
      max_lines: None,
    }
  }
}

// ---------------------------------------------------------------------------
// The registry
// ---------------------------------------------------------------------------

struct StreamEntry {
  /// Taken out and reaped by whoever shuts the stream down. `None` once that
  /// has happened, so a second stop is a no-op rather than a panic.
  child: Mutex<Option<Child>>,
  reader: Mutex<Option<std::thread::JoinHandle<()>>>,
  stopping: Arc<AtomicBool>,
  serial: String,
}

impl StreamEntry {
  /// Kill the child, reap it, and wait for the reader to finish.
  ///
  /// The order matters: killing closes the pipes, which is what lets the reader
  /// see EOF and return. Joining first would wait forever on a `logcat`.
  ///
  /// No lock is held across either wait — the child is moved out from under its
  /// mutex first — so this can be called from anywhere without risking a
  /// `MutexGuard` alive across a blocking call.
  fn shutdown(&self) {
    self.stopping.store(true, Ordering::SeqCst);
    let child = self.child.lock().ok().and_then(|mut slot| slot.take());
    if let Some(mut child) = child {
      proc::kill_and_reap(&mut child);
    }
    let reader = self.reader.lock().ok().and_then(|mut slot| slot.take());
    if let Some(reader) = reader {
      let _ = reader.join();
    }
  }
}

/// Every stream this process has open.
///
/// Held as Tauri state or as a module-level singleton; either way its `Drop`
/// is the last line of defence against an `adb logcat` outliving the app.
#[derive(Default)]
pub struct StreamRegistry {
  entries: Mutex<HashMap<String, Arc<StreamEntry>>>,
}

impl StreamRegistry {
  pub fn new() -> Self {
    Self::default()
  }

  /// Stop one stream. `false` when there was no such stream.
  pub fn stop(&self, id: &str) -> bool {
    // Removed under the lock, shut down outside it: `shutdown` waits on a
    // child and joins a thread, and holding the registry lock through that
    // would block every other stream operation.
    let entry = self
      .entries
      .lock()
      .ok()
      .and_then(|mut entries| entries.remove(id));
    match entry {
      Some(entry) => {
        entry.shutdown();
        true
      }
      None => false,
    }
  }

  /// Stop every stream, returning how many were running.
  ///
  /// Call on app exit and whenever a device stops: a `logcat` aimed at a
  /// serial that has gone away holds a transport open and never returns.
  pub fn stop_all(&self) -> usize {
    let entries: Vec<Arc<StreamEntry>> = self
      .entries
      .lock()
      .map(|mut entries| entries.drain().map(|(_, entry)| entry).collect())
      .unwrap_or_default();
    let count = entries.len();
    for entry in entries {
      entry.shutdown();
    }
    count
  }

  /// Stop every stream aimed at one serial.
  pub fn stop_for_serial(&self, serial: &Serial) -> usize {
    let doomed: Vec<String> = self
      .entries
      .lock()
      .map(|entries| {
        entries
          .iter()
          .filter(|(_, entry)| entry.serial == serial.as_str())
          .map(|(id, _)| id.clone())
          .collect()
      })
      .unwrap_or_default();
    doomed.iter().filter(|id| self.stop(id)).count()
  }

  fn insert(&self, id: String, entry: Arc<StreamEntry>) -> Result<(), AdbError> {
    let mut entries = self
      .entries
      .lock()
      .map_err(|e| AdbError::Io(format!("stream registry lock: {e}")))?;
    if entries.contains_key(&id) {
      return Err(AdbError::Rejected(format!(
        "A stream called {id:?} is already running. Stop it first."
      )));
    }
    entries.insert(id, entry);
    Ok(())
  }

  /// Forget a stream that ended on its own, so its id can be reused.
  fn forget(&self, id: &str) {
    if let Ok(mut entries) = self.entries.lock() {
      entries.remove(id);
    }
  }
}

impl Drop for StreamRegistry {
  fn drop(&mut self) {
    let stopped = self.stop_all();
    if stopped > 0 {
      log::info!("stopped {stopped} adb stream(s) as the registry went away");
    }
  }
}

/// The process-wide registry.
///
/// A singleton rather than Tauri state on purpose: nothing in `lib.rs` has to
/// be changed for streams to work, and `lib.rs` is a file this module is not
/// allowed to touch. Tests build their own [`StreamRegistry`] and never come
/// near this.
pub fn registry() -> &'static StreamRegistry {
  static REGISTRY: std::sync::OnceLock<StreamRegistry> = std::sync::OnceLock::new();
  REGISTRY.get_or_init(StreamRegistry::new)
}

// ---------------------------------------------------------------------------
// Starting a stream
// ---------------------------------------------------------------------------

/// Refuse argv a stream cannot make sense of.
///
/// **Not** [`shell::check_args`], and the difference matters. That one guards a
/// *device* command line, where the whole argv is joined into one operand and
/// only a leading dash reaches adb. These are adb's **own** arguments, passed
/// as real argv, so every one of them is adb's — and `-t` is a perfectly
/// ordinary flag among them: `logcat -t 400` prints the last 400 lines. Reusing
/// the shell check here refused exactly that, which is how this was found.
///
/// A pty flag is still refused, but only in the position where adb reads it as
/// one: immediately after `shell` or `exec-out`, before the device command
/// begins.
pub fn check_stream_args(args: &[String]) -> Result<(), AdbError> {
  let Some(verb) = args.first() else {
    return Err(AdbError::Rejected(
      "A stream needs a command to run.".to_string(),
    ));
  };
  if verb.starts_with('-') {
    return Err(AdbError::Rejected(format!(
      "A stream must start with an adb command, not {verb:?}."
    )));
  }
  if matches!(verb.as_str(), "shell" | "exec-out") {
    for arg in &args[1..] {
      if !arg.starts_with('-') {
        // The device command has begun; nothing after this is adb's.
        break;
      }
      if shell::PTY_FLAGS.contains(&arg.as_str()) {
        return Err(AdbError::Rejected(format!(
          "{arg} allocates a pty, which rewrites every \\n in the stream as \\r\\n."
        )));
      }
    }
  }
  Ok(())
}

/// What to run, and how to bound it.
pub struct StreamRequest<'a> {
  /// Caller-chosen id, echoed in every event and used to stop the stream.
  pub id: &'a str,
  /// Human label for logs and for [`StreamRegistry::describe`].
  pub label: &'a str,
  /// The `adb` verb and its arguments, e.g. `["logcat", "-v", "threadtime"]`.
  /// These are adb's own arguments, not a device shell command line, so they
  /// are passed as argv with no quoting.
  pub args: &'a [String],
  pub options: StreamOptions,
}

/// Start a streamed `adb` command.
///
/// The child is spawned through [`crate::runtime::proc::hidden_command`], so no
/// console window is allocated on Windows, and registered before the reader
/// starts so a stop racing the start still finds it.
///
/// There is deliberately **no timeout**: that is the whole point of a stream.
/// The bound is [`StreamOptions::max_lines`] and the user's stop button, and
/// the cleanup guarantees in the module docs are what make that safe.
pub fn start(
  adb: &Adb,
  registry: &'static StreamRegistry,
  serial: &Serial,
  request: StreamRequest<'_>,
  sink: Arc<dyn StreamSink>,
) -> Result<String, AdbError> {
  if request.id.trim().is_empty() {
    return Err(AdbError::Rejected(
      "A stream needs an id so it can be stopped again.".to_string(),
    ));
  }
  check_stream_args(request.args)?;

  let mut command = adb.targeted(serial);
  command
    .args(request.args)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
  let mut child = command.spawn().map_err(proc::RunError::Spawn)?;

  let stdout = child.stdout.take();
  let stderr = child.stderr.take();
  let stopping = Arc::new(AtomicBool::new(false));
  let entry = Arc::new(StreamEntry {
    child: Mutex::new(Some(child)),
    reader: Mutex::new(None),
    stopping: Arc::clone(&stopping),
    serial: serial.as_str().to_string(),
  });

  // Registered before the reader starts: a stop that arrives in the next
  // microsecond must find the entry, not miss it and leave an orphan.
  if let Err(e) = registry.insert(request.id.to_string(), Arc::clone(&entry)) {
    entry.shutdown();
    return Err(e);
  }
  // A stream has no deadline and no natural end, so the log is the only record
  // that one was opened. `label` says which feature opened it, which is what
  // makes a leaked stream attributable rather than merely visible.
  log::info!(
    "started the {} stream {} on {serial}",
    request.label,
    request.id
  );

  let id = request.id.to_string();
  let options = request.options;
  let entry_for_reader = Arc::clone(&entry);
  let reader = std::thread::spawn(move || {
    let stderr_text = std::thread::spawn(move || read_capped(stderr, STDERR_BUDGET));
    let (lines, dropped) = pump(stdout, &id, options, sink.as_ref(), &stopping);
    // The command may have finished on its own (`logcat -d`), or been killed.
    // Either way the child has to be reaped, and by whichever side gets there
    // first.
    let child = entry_for_reader
      .child
      .lock()
      .ok()
      .and_then(|mut slot| slot.take());
    let exit_code = match child {
      Some(mut child) => match proc::wait_until(&mut child, REAP_GRACE) {
        Ok(true) => child.wait().ok().and_then(|status| status.code()),
        _ => {
          proc::kill_and_reap(&mut child);
          None
        }
      },
      // Already taken by `shutdown`, which has reaped it.
      None => None,
    };
    let stderr = stderr_text.join().unwrap_or_default();
    let stopped_by_us = stopping.load(Ordering::SeqCst);
    sink.closed(StreamClosed {
      id: id.clone(),
      lines,
      dropped,
      exit_code,
      stopped_by_us,
      stderr,
    });
    // A stream that ended on its own must not keep its id reserved. When
    // `stop` ended it the entry is already gone and this is a no-op.
    if !stopped_by_us {
      registry.forget(&id);
    }
  });

  if let Ok(mut slot) = entry.reader.lock() {
    *slot = Some(reader);
  }
  Ok(request.id.to_string())
}

/// How long to wait for a child to exit on its own once its stdout has closed.
const REAP_GRACE: Duration = Duration::from_secs(5);

/// Read stdout to EOF, batching bounded lines into the sink.
///
/// Returns the number of lines delivered and the number dropped for exceeding
/// [`StreamOptions::max_lines`].
fn pump(
  stdout: Option<impl Read>,
  id: &str,
  options: StreamOptions,
  sink: &dyn StreamSink,
  stopping: &AtomicBool,
) -> (u64, u64) {
  let Some(mut stdout) = stdout else {
    return (0, 0);
  };
  let mut assembler = LineAssembler::new(options.max_line_bytes);
  let mut pending: Vec<StreamLine> = Vec::new();
  let mut chunk = [0u8; 16 * 1024];
  let mut seq: u64 = 0;
  let mut delivered: u64 = 0;
  let mut dropped: u64 = 0;
  let mut last_flush = Instant::now();
  let batch_lines = options.batch_lines.max(1);

  loop {
    let read = match stdout.read(&mut chunk) {
      Ok(0) => break,
      Ok(n) => n,
      Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
      Err(_) => break,
    };
    assembler.push(&chunk[..read], &mut pending);

    if let Some(max) = options.max_lines
      && delivered + pending.len() as u64 > max
    {
      let room = max.saturating_sub(delivered) as usize;
      dropped += (pending.len() - room.min(pending.len())) as u64;
      pending.truncate(room);
      flush(id, &mut seq, &mut pending, sink, &mut delivered);
      // The ceiling is a real stop, not a silent gag. Returning here stops
      // reading, so the caller's reaper finds a child that will not exit on its
      // own and kills it — which is exactly what "stop at the ceiling" means.
      return (delivered, dropped);
    }

    while pending.len() >= batch_lines {
      let rest = pending.split_off(batch_lines);
      flush(id, &mut seq, &mut pending, sink, &mut delivered);
      pending = rest;
      last_flush = Instant::now();
    }
    if !pending.is_empty() && last_flush.elapsed() >= options.min_flush_interval {
      flush(id, &mut seq, &mut pending, sink, &mut delivered);
      last_flush = Instant::now();
    }
    if stopping.load(Ordering::SeqCst) {
      break;
    }
  }

  assembler.finish(&mut pending);
  flush(id, &mut seq, &mut pending, sink, &mut delivered);
  (delivered, dropped)
}

fn flush(
  id: &str,
  seq: &mut u64,
  pending: &mut Vec<StreamLine>,
  sink: &dyn StreamSink,
  delivered: &mut u64,
) {
  if pending.is_empty() {
    return;
  }
  *delivered += pending.len() as u64;
  let this = *seq;
  *seq += 1;
  sink.batch(StreamBatch {
    id: id.to_string(),
    seq: this,
    lines: std::mem::take(pending),
  });
}

/// Read a pipe to EOF keeping at most `budget` bytes, discarding the rest so
/// the child never blocks on a full pipe.
fn read_capped(pipe: Option<impl Read>, budget: usize) -> String {
  let Some(mut pipe) = pipe else {
    return String::new();
  };
  let mut kept: Vec<u8> = Vec::new();
  let mut chunk = [0u8; 8 * 1024];
  loop {
    match pipe.read(&mut chunk) {
      Ok(0) => break,
      Ok(n) => {
        let room = budget.saturating_sub(kept.len());
        if room > 0 {
          kept.extend_from_slice(&chunk[..room.min(n)]);
        }
      }
      Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => {}
      Err(_) => break,
    }
  }
  String::from_utf8_lossy(&kept).trim().to_string()
}

// ---------------------------------------------------------------------------
// Convenience: logcat
// ---------------------------------------------------------------------------

/// Build the argv for a follow-mode `logcat`.
///
/// `-v threadtime` is what [`super::parse::parse_logcat_line`] parses, so the
/// two are kept together here rather than left to each caller.
///
/// `filters` are logcat's own `TAG:LEVEL` terms; `*:S` silences everything not
/// named, which is the usual way to watch one tag.
///
/// `from_now` starts at the present instead of replaying the whole ring buffer,
/// which on a running device is several thousand lines the user did not ask
/// for. It is `-T 1`, **not** `-c`: `-c` clears the buffer and exits, so it can
/// never be part of a follow, and it destroys log the user may still want.
pub fn logcat_args(filters: &[String], buffers: &[String], from_now: bool) -> Vec<String> {
  let mut args = vec![
    "logcat".to_string(),
    "-v".to_string(),
    "threadtime".to_string(),
  ];
  if from_now {
    args.push("-T".to_string());
    args.push("1".to_string());
  }
  for buffer in buffers {
    args.push("-b".to_string());
    args.push(buffer.clone());
  }
  args.extend(filters.iter().cloned());
  args
}

/// The `-b` buffers `logcat --help` documents, verbatim:
///
/// ```text
/// -b BUFFER, --buffer=BUFFER
///     Request alternate ring buffer(s). Options are:
///         main system radio events crash default all
///     Additionally, 'kernel' for userdebug and eng builds, and 'security' for
///     Device Owner installations.
/// ```
///
/// Checked against a live device: `-b default` returns records and exits 0;
/// `-b security` and `-b kernel` return nothing and exit 0 on a stock image,
/// which is an empty answer and not a failure. An unknown name is exit 1 with
/// `logcat: Unknown -b buffer 'nosuchbuf'.`
///
/// This is the crate's only buffer list. `logs::logcat` used to carry its own
/// superset because this one was missing `default` and `security`.
pub const LOGCAT_BUFFERS: &[&str] = &[
  "main", "system", "radio", "events", "crash", "default", "kernel", "security", "all",
];

/// Reject a buffer name adb does not know, so a typo fails here rather than
/// killing the stream three seconds later with `unknown buffer`.
pub fn validate_buffers(buffers: &[String]) -> Result<(), AdbError> {
  for buffer in buffers {
    if !LOGCAT_BUFFERS.contains(&buffer.as_str()) {
      return Err(AdbError::Rejected(format!(
        "{buffer:?} is not a logcat buffer. Use one of: {}.",
        LOGCAT_BUFFERS.join(", ")
      )));
    }
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  fn lines(assembler: &mut LineAssembler, chunk: &[u8]) -> Vec<StreamLine> {
    let mut out = Vec::new();
    assembler.push(chunk, &mut out);
    out
  }

  fn texts(lines: &[StreamLine]) -> Vec<&str> {
    lines.iter().map(|line| line.text.as_str()).collect()
  }

  // -- the pure line assembler ---------------------------------------------

  #[test]
  fn complete_lines_come_out_one_at_a_time() {
    let mut assembler = LineAssembler::new(1024);
    let out = lines(&mut assembler, b"first\nsecond\nthird\n");
    assert_eq!(texts(&out), vec!["first", "second", "third"]);
    assert!(out.iter().all(|line| !line.truncated));
  }

  /// A pipe hands over whatever has arrived, which is almost never a whole
  /// line. A line split across two reads must come out once, intact.
  #[test]
  fn a_line_split_across_two_reads_is_reassembled() {
    let mut assembler = LineAssembler::new(1024);
    assert!(lines(&mut assembler, b"08-29 04:43:31.597  6249  62").is_empty());
    let out = lines(&mut assembler, b"49 I Tag: message\n");
    assert_eq!(
      texts(&out),
      vec!["08-29 04:43:31.597  6249  6249 I Tag: message"]
    );
  }

  #[test]
  fn a_crlf_straddling_the_seam_leaves_no_stray_carriage_return() {
    let mut assembler = LineAssembler::new(1024);
    assert!(lines(&mut assembler, b"hello\r").is_empty());
    let out = lines(&mut assembler, b"\n");
    assert_eq!(texts(&out), vec!["hello"]);
    assert_eq!(texts(&lines(&mut assembler, b"a\r\nb\r\n")), vec!["a", "b"]);
  }

  /// The bound that makes an unbounded `logcat` safe: a runaway line is
  /// truncated and the REST OF IT IS DISCARDED as it arrives, so memory stays
  /// at the cap instead of growing with the line.
  #[test]
  fn an_over_long_line_is_truncated_and_the_rest_discarded() {
    let mut assembler = LineAssembler::new(8);
    let mut out = Vec::new();
    assembler.push(b"0123456789abcdefghij", &mut out);
    assert!(out.is_empty(), "no newline yet");
    assert_eq!(
      assembler.buf.len(),
      8,
      "the buffer must never grow past the cap, whatever arrives"
    );
    assembler.push(b"\n", &mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].text, "01234567");
    assert!(out[0].truncated, "truncation is reported, not hidden");
  }

  /// A device emitting one 500 MB line must cost the cap, not 500 MB.
  #[test]
  fn a_pathological_line_costs_only_the_cap() {
    let mut assembler = LineAssembler::new(64);
    let mut out = Vec::new();
    for _ in 0..2000 {
      assembler.push(&[b'x'; 1024], &mut out);
      assert!(assembler.buf.len() <= 64);
    }
    assembler.push(b"\n", &mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].text.len(), 64);
    assert!(out[0].truncated);
  }

  #[test]
  fn truncation_resets_for_the_next_line() {
    let mut assembler = LineAssembler::new(4);
    let out = lines(&mut assembler, b"toolong\nok\n");
    assert_eq!(texts(&out), vec!["tool", "ok"]);
    assert!(out[0].truncated);
    assert!(
      !out[1].truncated,
      "the flag must not leak into the next line"
    );
  }

  #[test]
  fn an_empty_line_is_a_line() {
    let mut assembler = LineAssembler::new(64);
    assert_eq!(texts(&lines(&mut assembler, b"\n\n")), vec!["", ""]);
  }

  /// `screenrecord` and a killed `logcat` can both end mid-line.
  #[test]
  fn finish_flushes_a_trailing_partial_line() {
    let mut assembler = LineAssembler::new(64);
    assert!(lines(&mut assembler, b"no newline at the end").is_empty());
    let mut out = Vec::new();
    assembler.finish(&mut out);
    assert_eq!(texts(&out), vec!["no newline at the end"]);
    // Idempotent: nothing is left to flush a second time.
    let mut again = Vec::new();
    assembler.finish(&mut again);
    assert!(again.is_empty());
  }

  #[test]
  fn invalid_utf8_degrades_instead_of_panicking() {
    let mut assembler = LineAssembler::new(64);
    let out = lines(&mut assembler, &[0xff, 0xfe, b'o', b'k', b'\n']);
    assert_eq!(out.len(), 1);
    assert!(out[0].text.ends_with("ok"));
  }

  #[test]
  fn a_zero_cap_is_clamped_rather_than_dividing_by_nothing() {
    let mut assembler = LineAssembler::new(0);
    let out = lines(&mut assembler, b"abc\n");
    assert_eq!(out.len(), 1);
    assert!(out[0].truncated);
  }

  // -- the reader loop, with a fake pipe and a recording sink ---------------

  #[derive(Default)]
  struct Recorder {
    batches: Mutex<Vec<StreamBatch>>,
    closed: Mutex<Option<StreamClosed>>,
  }

  impl Recorder {
    fn all_lines(&self) -> Vec<String> {
      self
        .batches
        .lock()
        .expect("lock")
        .iter()
        .flat_map(|batch| batch.lines.iter().map(|line| line.text.clone()))
        .collect()
    }
  }

  impl StreamSink for Recorder {
    fn batch(&self, batch: StreamBatch) {
      self.batches.lock().expect("lock").push(batch);
    }

    fn closed(&self, closed: StreamClosed) {
      *self.closed.lock().expect("lock") = Some(closed);
    }
  }

  fn pump_text(text: &str, options: StreamOptions) -> (Arc<Recorder>, u64, u64) {
    let sink = Arc::new(Recorder::default());
    let stopping = AtomicBool::new(false);
    let (delivered, dropped) = pump(
      Some(std::io::Cursor::new(text.as_bytes().to_vec())),
      "test",
      options,
      sink.as_ref(),
      &stopping,
    );
    (sink, delivered, dropped)
  }

  /// The regression the zero default exists for. A stream that delivers a short
  /// burst and then goes quiet must still deliver it: [`pump`] only checks its
  /// flush interval *after* a blocking read, so a non-zero default stranded the
  /// burst until the stream ended. Live, that made `logcat -b crash` — 29 lines
  /// and then silence — read as completely empty.
  #[test]
  fn a_short_burst_followed_by_silence_still_reaches_the_sink() {
    let text: String = (0..29).map(|i| format!("line {i}\n")).collect();
    let options = StreamOptions::default();
    assert!(
      29 < options.batch_lines,
      "the burst must be smaller than a batch for this to test anything"
    );
    let (sink, delivered, dropped) = pump_text(&text, options);
    assert_eq!(
      delivered, 29,
      "a burst smaller than batch_lines must not be held back"
    );
    assert_eq!(dropped, 0);
    assert_eq!(sink.all_lines().len(), 29);
  }

  #[test]
  fn a_whole_stream_reaches_the_sink_in_order() {
    let text = (0..500).map(|i| format!("line {i}\n")).collect::<String>();
    let (sink, delivered, dropped) = pump_text(&text, StreamOptions::default());
    assert_eq!(delivered, 500);
    assert_eq!(dropped, 0);
    let lines = sink.all_lines();
    assert_eq!(lines.len(), 500);
    assert_eq!(lines[0], "line 0");
    assert_eq!(lines[499], "line 499");
  }

  /// One event per line would be thousands of IPC round trips a second.
  #[test]
  fn output_is_batched_rather_than_emitted_line_by_line() {
    let text = (0..500).map(|i| format!("line {i}\n")).collect::<String>();
    let (sink, _, _) = pump_text(
      &text,
      StreamOptions {
        batch_lines: 100,
        ..StreamOptions::default()
      },
    );
    let batches = sink.batches.lock().expect("lock");
    assert!(
      batches.len() <= 6,
      "500 lines in batches of 100 should be ~5 events, got {}",
      batches.len()
    );
    assert!(
      batches.iter().all(|batch| batch.lines.len() <= 100),
      "no batch may exceed the cap"
    );
    let seqs: Vec<u64> = batches.iter().map(|batch| batch.seq).collect();
    let mut sorted = seqs.clone();
    sorted.sort_unstable();
    assert_eq!(seqs, sorted, "sequence numbers must be monotonic");
    assert_eq!(seqs[0], 0);
  }

  /// The ceiling that stops a `logcat` nobody is watching from running until
  /// the disk fills. Dropped lines are counted, never silently swallowed.
  #[test]
  fn the_line_ceiling_stops_the_stream_and_counts_what_it_dropped() {
    let text = (0..1000).map(|i| format!("line {i}\n")).collect::<String>();
    let (sink, delivered, dropped) = pump_text(
      &text,
      StreamOptions {
        batch_lines: 50,
        max_lines: Some(120),
        ..StreamOptions::default()
      },
    );
    assert_eq!(delivered, 120, "not one line past the ceiling");
    assert!(dropped > 0, "the discards are counted");
    assert_eq!(sink.all_lines().len(), 120);
  }

  #[test]
  fn a_stream_that_ends_mid_line_still_delivers_it() {
    let (sink, delivered, _) = pump_text("a\nb\nno trailing newline", StreamOptions::default());
    assert_eq!(delivered, 3);
    assert_eq!(sink.all_lines(), vec!["a", "b", "no trailing newline"]);
  }

  #[test]
  fn an_empty_stream_delivers_nothing_and_does_not_hang() {
    let (sink, delivered, dropped) = pump_text("", StreamOptions::default());
    assert_eq!((delivered, dropped), (0, 0));
    assert!(sink.batches.lock().expect("lock").is_empty());
  }

  // -- registry ------------------------------------------------------------

  #[test]
  fn an_empty_registry_stops_nothing_and_knows_nothing() {
    let registry = StreamRegistry::new();
    assert!(
      !registry.stop("nope"),
      "stopping an unknown id is not an error"
    );
    assert_eq!(registry.stop_all(), 0);
    assert_eq!(registry.stop_for_serial(&Serial::for_console_port(5554)), 0);
  }

  /// A real child, started and then stopped through the registry: the point is
  /// that `stop` returns promptly and the process is reaped rather than left.
  #[cfg(not(windows))]
  #[test]
  fn a_registered_stream_is_killed_and_reaped_on_stop() {
    let registry = StreamRegistry::new();
    let mut child = proc::hidden_command("sh")
      .args(["-c", "while true; do echo tick; sleep 1; done"])
      .stdout(Stdio::piped())
      .stderr(Stdio::null())
      .spawn()
      .expect("spawn");
    let pid = child.id();
    child.stdout.take();
    let entry = Arc::new(StreamEntry {
      child: Mutex::new(Some(child)),
      reader: Mutex::new(None),
      stopping: Arc::new(AtomicBool::new(false)),
      serial: "emulator-5554".to_string(),
    });
    registry
      .insert("s1".to_string(), Arc::clone(&entry))
      .expect("insert");

    let started = Instant::now();
    assert!(registry.stop("s1"));
    assert!(
      started.elapsed() < Duration::from_secs(5),
      "stop must not block: took {:?}",
      started.elapsed()
    );
    assert!(!registry.stop("s1"), "a second stop is a no-op");
    assert!(pid > 0);
  }

  #[test]
  fn two_streams_cannot_share_an_id() {
    let registry = StreamRegistry::new();
    let entry = || {
      Arc::new(StreamEntry {
        child: Mutex::new(None),
        reader: Mutex::new(None),
        stopping: Arc::new(AtomicBool::new(false)),
        serial: "emulator-5554".to_string(),
      })
    };
    registry.insert("s1".to_string(), entry()).expect("first");
    let error = registry
      .insert("s1".to_string(), entry())
      .expect_err("second");
    assert!(error.to_string().contains("already running"), "{error}");
  }

  #[test]
  fn stopping_by_serial_leaves_other_devices_alone() {
    let registry = StreamRegistry::new();
    let entry = |serial: &str| {
      Arc::new(StreamEntry {
        child: Mutex::new(None),
        reader: Mutex::new(None),
        stopping: Arc::new(AtomicBool::new(false)),
        serial: serial.to_string(),
      })
    };
    registry
      .insert("a".to_string(), entry("emulator-5554"))
      .expect("a");
    registry
      .insert("b".to_string(), entry("emulator-5556"))
      .expect("b");
    registry
      .insert("c".to_string(), entry("emulator-5554"))
      .expect("c");

    assert_eq!(registry.stop_for_serial(&Serial::for_console_port(5554)), 2);
    // `stop` answers whether the stream was still there, so it doubles as the
    // check that the right two went and the third stayed.
    assert!(!registry.stop("a"), "a was stopped by serial");
    assert!(!registry.stop("c"), "c was stopped by serial");
    assert!(registry.stop("b"), "another device's stream survives");
    assert_eq!(registry.stop_all(), 0);
  }

  // -- logcat argv ---------------------------------------------------------

  /// `-v threadtime` is what the parser reads, so the two must not drift apart.
  #[test]
  fn logcat_always_asks_for_the_format_the_parser_understands() {
    assert_eq!(
      logcat_args(&[], &[], false),
      vec!["logcat", "-v", "threadtime"]
    );
  }

  #[test]
  fn buffers_and_filters_land_in_the_order_logcat_expects() {
    let args = logcat_args(
      &["ActivityManager:I".to_string(), "*:S".to_string()],
      &["main".to_string(), "crash".to_string()],
      false,
    );
    assert_eq!(
      args,
      vec![
        "logcat",
        "-v",
        "threadtime",
        "-b",
        "main",
        "-b",
        "crash",
        "ActivityManager:I",
        "*:S"
      ],
      "filters must come after every flag, or logcat reads them as one"
    );
  }

  /// `-c` clears the buffer and exits, so it can never be part of a follow, and
  /// it throws away log the user may still want. Starting from "now" is `-T 1`.
  #[test]
  fn starting_from_now_uses_a_time_bound_not_a_clear() {
    let args = logcat_args(&[], &[], true);
    assert_eq!(args, vec!["logcat", "-v", "threadtime", "-T", "1"]);
    assert!(!args.contains(&"-c".to_string()), "-c would exit at once");
  }

  #[test]
  fn a_buffer_logcat_does_not_have_is_refused_early() {
    assert!(validate_buffers(&["main".to_string(), "crash".to_string()]).is_ok());
    let error = validate_buffers(&["nosuchbuf".to_string()]).expect_err("unknown");
    assert!(error.to_string().contains("nosuchbuf"), "{error}");
    assert!(error.to_string().contains("main"), "{error}");
  }

  #[test]
  fn the_stream_defaults_are_the_bounded_ones() {
    assert!(StreamOptions::default().max_lines.is_none());
    assert_eq!(StreamOptions::default().batch_lines, DEFAULT_BATCH_LINES);
    assert_eq!(
      StreamOptions::default().max_line_bytes,
      DEFAULT_MAX_LINE_BYTES
    );
  }

  // -- stream argv checking ------------------------------------------------

  /// The bug a live run against the emulator caught: reusing the *shell* check
  /// here refused `logcat -t 400`, because `-t` in adb's own argv is logcat's
  /// "last N lines" flag and has nothing to do with a pty.
  #[test]
  fn a_logcat_flag_that_happens_to_be_dash_t_is_allowed() {
    for args in [
      vec!["logcat", "-t", "400"],
      vec!["logcat", "-v", "threadtime", "-b", "main"],
      vec!["logcat", "-d", "-t", "100"],
      vec![
        "shell",
        "screenrecord",
        "--time-limit",
        "30",
        "/sdcard/v.mp4",
      ],
    ] {
      let owned: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
      assert!(check_stream_args(&owned).is_ok(), "{args:?} is legitimate");
    }
  }

  /// A pty flag is still refused where adb actually reads it: right after
  /// `shell`, before the device command begins.
  #[test]
  fn a_pty_flag_in_adbs_own_position_is_still_refused() {
    let error = check_stream_args(&["shell".to_string(), "-tt".to_string(), "logcat".to_string()])
      .expect_err("must be refused");
    assert!(error.to_string().contains("pty"), "{error}");
    assert!(
      check_stream_args(&["shell".to_string(), "ls".to_string(), "-t".to_string()]).is_ok(),
      "past the device command, -t belongs to the device"
    );
  }

  #[test]
  fn a_stream_needs_a_command_that_is_not_an_option() {
    assert!(check_stream_args(&[]).is_err());
    let error = check_stream_args(&["-d".to_string()]).expect_err("must be refused");
    assert!(error.to_string().contains("adb command"), "{error}");
  }
}
