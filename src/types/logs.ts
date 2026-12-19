/**
 * Types for logcat, bug reports and crash capture.
 *
 * These mirror the serde shapes in `src-tauri/src/logs/` and
 * `src-tauri/src/commands/logs.rs` exactly, field name for field name. Nothing
 * here is cached across a session: a log stream describes a device as it is
 * right now.
 *
 * Every command takes a device `id` from `devices.json`, never a serial. The
 * backend turns the id into a serial and then **proves** the emulator on that
 * console port is still the AVD the record names. That check matters more here
 * than almost anywhere else: a logcat aimed at a recycled port would stream a
 * different device's log, and a bug report taken from one is a full dump of a
 * device the user never asked about.
 *
 * ## The three things this feature is bounded by
 *
 * 1. **The ring buffer.** `start_logcat` keeps at most `capacity` records in
 *    memory and evicts the oldest. `LogcatStatus.dropped` is how many have gone.
 * 2. **The event rate.** Records arrive batched on a fixed interval, not one
 *    event per line. A device logging 5 000 lines a second still produces four
 *    events a second.
 * 3. **The event payload.** Each batch carries at most a fixed number of
 *    records; `LogBatch.coalesced` counts the ones that were pushed out of the
 *    outbox by newer lines. They are *not* lost — they are still in the ring
 *    buffer, so widening or re-applying a filter brings them back.
 */

import { invoke } from "@tauri-apps/api/core";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { listen } from "@tauri-apps/api/event";

/* -------------------------------------------------------------------------- */
/* Records                                                                    */
/* -------------------------------------------------------------------------- */

/**
 * A logcat priority, as `crate::adb::parse::LogLevel` serialises it.
 *
 * `{ unknown: string }` is not a bug: the parser keeps a priority letter it has
 * never seen rather than guessing, so a future priority shows up as itself
 * instead of being flattened into `"verbose"`.
 */
export type LogLevel =
  | "verbose"
  | "debug"
  | "info"
  | "warn"
  | "error"
  | "fatal"
  | "silent"
  | { unknown: string };

/** The priority letters logcat itself uses, weakest first. */
export const LOG_LEVEL_LETTERS = ["V", "D", "I", "W", "E", "F", "S"] as const;
export type LogLevelLetter = (typeof LOG_LEVEL_LETTERS)[number];

/** The single letter for a level, for rendering a gutter column. */
export function levelLetter(level: LogLevel): string {
  if (typeof level === "object") return level.unknown;
  return (
    {
      verbose: "V",
      debug: "D",
      info: "I",
      warn: "W",
      error: "E",
      fatal: "F",
      silent: "S",
    } as const
  )[level];
}

/**
 * What a line turned out to be.
 *
 * - `entry` — a parsed `-v threadtime` record; every field is populated.
 * - `divider` — `--------- beginning of main`, printed when logcat switches
 *   buffers. Note this is **not** a crash marker, even for the crash buffer.
 * - `raw` — anything else, kept verbatim in `message`. `logcat: Unknown -b
 *   buffer 'x'.` arrives this way, which is why a field filter never hides it.
 */
export type RecordKind = "entry" | "divider" | "raw";

/**
 * One line of the log.
 *
 * The parser is total: every line becomes a record, nothing is dropped and a
 * malformed line becomes `raw` rather than an error.
 *
 * `timestamp` is exactly as logcat printed it (`08-29 05:28:38.511`). It is not
 * a `Date`: `-v threadtime` carries no year and no time zone, so any instant
 * built from it would be a guess.
 */
export interface LogRecord {
  /** Monotonic within a session. Use it as the list key. */
  seq: number;
  kind: RecordKind;
  timestamp: string | null;
  pid: number | null;
  tid: number | null;
  level: LogLevel | null;
  tag: string | null;
  /** The message for an entry; the whole line for a divider or a raw record. */
  message: string;
  /** The line was longer than the per-line cap and the rest was discarded. */
  truncated: boolean;
}

/* -------------------------------------------------------------------------- */
/* Filtering                                                                  */
/* -------------------------------------------------------------------------- */

/**
 * The host-side view over the ring buffer. Every field narrows further; an
 * empty filter matches everything.
 *
 * Changing this is free: `set_logcat_filter` re-runs it over the buffer the
 * stream has already collected and hands back the whole matching history. The
 * stream is never restarted and no line is ever lost by narrowing.
 */
export interface LogFilter {
  min_level: LogLevel | null;
  /** Exact and case-sensitive, because liblog tags are. */
  tags: string[];
  pids: number[];
  /**
   * Followed packages. A new process of one joins `pids` when it starts; a
   * package that is not running matches nothing.
   */
  packages: string[];
  /** Case-insensitive substring over the tag and the message. */
  search: string | null;
  /**
   * Whether dividers and unparsable lines survive a field filter. Default
   * `true`, and the default is load-bearing: a `logcat: Unknown -b buffer`
   * notice has no pid, tag or level, and hiding it would hide the reason the
   * filtered view is empty.
   */
  include_structural: boolean;
}

/** Why part of a filter could not be handed to `logcat` itself. */
export type PushdownNote =
  { kind: "multiple_pids"; count: number } | { kind: "search_stays_host" };

/**
 * The part of a filter `logcat` itself is enforcing.
 *
 * Empty unless the stream was started with `push_filter_to_device`. Read
 * `LogcatStatus.pushdown_notes` for the plain-English version of `notes`.
 */
export interface DevicePushdown {
  /** logcat's own trailing `TAG:PRIORITY` terms, e.g. `["MyTag:I", "*:S"]`. */
  filterspec: string[];
  /** `--pid=N`. Never set for more than one pid: logcat accepts only one. */
  pid: number | null;
  notes: PushdownNote[];
}

/**
 * The `-b` buffers this device's logcat accepts, from its own `--help`.
 *
 * `security` needs a Device Owner installation and `kernel` needs a userdebug
 * or eng build; on a stock emulator image both return nothing and exit 0, which
 * is an empty answer rather than a failure.
 */
export const LOGCAT_BUFFERS = [
  "main",
  "system",
  "radio",
  "events",
  "crash",
  "default",
  "kernel",
  "security",
  "all",
] as const;
export type LogcatBuffer = (typeof LOGCAT_BUFFERS)[number];

/* -------------------------------------------------------------------------- */
/* Requests                                                                   */
/* -------------------------------------------------------------------------- */

/**
 * A filter as the frontend sends it. Every field is optional.
 *
 * `packages` is the only field that costs a round trip to the device: the
 * backend resolves each package name to its pids with `pidof`, falling back to
 * `ps -A`. A package that is not running resolves to no pids, which is an
 * answer and not an error — see `PackagePids`.
 */
export interface FilterRequest {
  /** `V`, `D`, `I`, `W`, `E`, `F` or `S`. Case-insensitive. */
  min_level?: LogLevelLetter | string | null;
  tags?: string[];
  pids?: number[];
  packages?: string[];
  search?: string | null;
  include_structural?: boolean | null;
}

/** How to start a stream. */
export interface StartLogcatRequest {
  /** Empty means logcat's own default, `main,system,crash,kernel`. */
  buffers?: LogcatBuffer[] | string[];
  filter?: FilterRequest;
  /**
   * Also hand the filter to `logcat` itself, cutting the volume at the source.
   *
   * Off by default, and that default is the right one. Pushed down, the
   * excluded lines are never sent at all, so widening the filter later shows
   * nothing for the period the narrow one was running. Turn it on only for a
   * device that is genuinely flooding.
   */
  push_filter_to_device?: boolean;
  /** Start at the present rather than replaying the device's ring buffer. */
  from_now?: boolean;
  /** Records held in memory. Omit for the backend default. */
  buffer_capacity?: number | null;
}

/* -------------------------------------------------------------------------- */
/* Responses and events                                                       */
/* -------------------------------------------------------------------------- */

/** One package and the processes it is running as. Empty means not running. */
export interface PackagePids {
  package: string;
  pids: number[];
}

/** What a filter request turned into. */
export interface ResolvedFilter {
  filter: LogFilter;
  packages: PackagePids[];
}

/** What a stream is doing, and what it has cost so far. */
export interface LogcatStatus {
  device_id: string;
  running: boolean;
  /** The adb argv, so the UI can show exactly what is being run. */
  args: string[];
  buffers: string[];
  filter: LogFilter;
  pushdown: DevicePushdown;
  /** Records held right now. */
  buffered: number;
  capacity: number;
  /** Records evicted from the ring for want of room, over the session's life. */
  dropped: number;
  /** Records coalesced out of an outgoing batch, over the session's life. */
  coalesced: number;
  /** Lines received from adb. */
  received: number;
  /** Records passing the current filter. */
  matching: number;
  /** Roughly how much memory the ring holds. */
  approx_bytes: number;
  /** Crashes still remembered (capped). */
  crashes: number;
  /** Crashes recognised over the whole session, including evicted ones. */
  crashes_seen: number;
  /** A crash block is still being assembled. */
  crash_in_progress: boolean;
  /** Plain-English versions of `pushdown.notes`. */
  pushdown_notes: string[];
  started_at: string;
}

/** A batch of new records. Payload of the `logcat-batch` event. */
export interface LogBatch {
  device_id: string;
  /** Monotonic per session; a gap means an event was lost in transit. */
  seq: number;
  records: LogRecord[];
  /**
   * Records that passed the filter but were pushed out of the outbox by newer
   * ones before this event went out. They are still in the ring buffer.
   */
  coalesced: number;
  /** Records evicted from the ring buffer over the life of the session. */
  dropped: number;
}

/** Why a stream ended. Payload of the `logcat-closed` event. */
export interface LogcatClosed {
  device_id: string;
  lines: number;
  /** `null` when the child was killed, which is the normal shape of a stop. */
  exit_code: number | null;
  stopped_by_us: boolean;
  /** `logcat: Unknown -b buffer 'x'.` is how a bad start explains itself. */
  stderr: string;
}

/** The stream lost its device (a guest reboot) or has it again. */
export interface LogcatConnection {
  device_id: string;
  connected: boolean;
}

export interface StartedLogcat {
  status: LogcatStatus;
  resolved: ResolvedFilter;
}

export interface FilteredLogcat {
  /** The whole matching history, so the view can be replaced outright. */
  records: LogRecord[];
  status: LogcatStatus;
  resolved: ResolvedFilter;
}

/* -------------------------------------------------------------------------- */
/* Export                                                                     */
/* -------------------------------------------------------------------------- */

/**
 * - `text` — the original lines, byte for byte. A real `logcat -v threadtime`
 *   capture any other tool can read, stack-trace indentation included.
 * - `jsonl` — one JSON record per line, for scripts.
 */
export type ExportFormat = "text" | "jsonl";

export interface ExportOutcome {
  path: string;
  records: number;
  bytes: number;
  /** The ring had already evicted records, so the file is not the whole session. */
  truncated: boolean;
  dropped: number;
}

/* -------------------------------------------------------------------------- */
/* Crashes                                                                    */
/* -------------------------------------------------------------------------- */

/**
 * - `java_exception` — an uncaught Java or Kotlin exception; the process is gone.
 * - `native` — a native signal and the tombstone `debuggerd` wrote about it.
 * - `anr` — Application Not Responding; the process is alive but wedged.
 */
export type CrashKind = "java_exception" | "native" | "anr";

/** The `logs.crash.kind.*` translation key for a kind. */
export function crashKindKey(kind: CrashKind): string {
  return `logs.crash.kind.${kind}`;
}

/**
 * One recognised crash. Payload of the `logcat-crash` event, and the element
 * type of `list_crashes`.
 *
 * `pid` is the process that **died**. For a native crash that is deliberately
 * not the pid on the tombstone's own log records, which belong to `debuggerd`.
 */
export interface CrashEvent {
  /** `<device id>:<seq of the first line>`. Stable for the session. */
  id: string;
  device_id: string;
  kind: CrashKind;
  timestamp: string;
  pid: number | null;
  tid: number | null;
  /** The process or package name, when the block names one. */
  process: string | null;
  /** One line for a list row: the exception, the abort message or the ANR reason. */
  summary: string;
  /** The block itself, as the original log lines. */
  lines: string[];
  /** The block hit the line cap; the rest is still in the ring buffer. */
  truncated: boolean;
  first_seq: number;
  last_seq: number;
}

/**
 * Whether the emulator can snapshot itself when an app crashes, via its console
 * `icebox` command.
 *
 * - `available` — the build has `icebox` and snapshots are possible.
 * - `read_only_conflict` — the build has `icebox`, but this device runs
 *   `-read-only` so the snapshot it would take cannot be written.
 * - `unsupported` — this emulator build has no `icebox` command.
 * - `unknown` — the console could not be asked. Different from `unsupported`,
 *   and a user acts on it differently: show `reason`, do not say "not supported".
 */
export type IceboxSupport =
  | { state: "available" }
  | { state: "read_only_conflict" }
  | { state: "unsupported" }
  | { state: "unknown"; reason: string };

export interface CrashReport {
  device_id: string;
  crashes: CrashEvent[];
  snapshot_on_crash: IceboxSupport;
}

/* -------------------------------------------------------------------------- */
/* Bug reports                                                                */
/* -------------------------------------------------------------------------- */

/**
 * - `starting` — spawned; `dumpstate` has not reported anything yet.
 * - `generating` — collecting. This is the long part.
 * - `pulling` — the zip exists on the device and is being copied to the host.
 */
export type BugreportPhase = "starting" | "generating" | "pulling";

/** Payload of the `bugreport-progress` event. */
export interface BugreportProgress {
  device_id: string;
  phase: BugreportPhase;
  /** 0-100, already clamped. */
  percent: number;
  current: number;
  /** `dumpstate`'s own step estimate, which a run can genuinely exceed. */
  total: number;
  elapsed_ms: number;
}

export type BugreportStatus = "completed" | "failed" | "cancelled";

/** Payload of the `bugreport-finished` event. */
export interface BugreportOutcome {
  device_id: string;
  status: BugreportStatus;
  /** Where the zip landed on this machine. `null` unless it completed. */
  path: string | null;
  bytes: number;
  /** Where it was written on the device, once that was chosen. */
  device_path: string | null;
  /** A sentence for the user. Never just "failed". */
  message: string;
  elapsed_ms: number;
  /**
   * `true` when the host stopped waiting but `dumpstate` is still running on
   * the device. Cancelling a bug report cannot stop the device: measured,
   * killing the adb side leaves `dumpstate` alive and `setprop ctl.stop
   * dumpstate` does not stop it either. Show
   * `logs.bugreport.cancelledDeviceBusy` when this is set, or the emulator will
   * look mysteriously busy for the next minute.
   */
  device_still_working: boolean;
}

/* -------------------------------------------------------------------------- */
/* Event names                                                                */
/* -------------------------------------------------------------------------- */

export const LOGS_EVENTS = {
  logcatBatch: "logcat-batch",
  logcatClosed: "logcat-closed",
  logcatConnection: "logcat-connection",
  crash: "logcat-crash",
  bugreportProgress: "bugreport-progress",
  bugreportFinished: "bugreport-finished",
} as const;

/* -------------------------------------------------------------------------- */
/* Commands                                                                   */
/* -------------------------------------------------------------------------- */

export function startLogcat(
  id: string,
  request: StartLogcatRequest = {},
): Promise<StartedLogcat> {
  return invoke<StartedLogcat>("start_logcat", { id, request });
}

/** `false` when nothing was running. Safe to call twice. */
export function stopLogcat(id: string): Promise<boolean> {
  return invoke<boolean>("stop_logcat", { id });
}

/** `null` when no stream is running, which is a normal answer, not an error. */
export function logcatStatus(id: string): Promise<LogcatStatus | null> {
  return invoke<LogcatStatus | null>("logcat_status", { id });
}

/**
 * Change the view without restarting the stream. Returns the whole matching
 * history from the ring buffer.
 */
export function setLogcatFilter(
  id: string,
  filter: FilterRequest,
): Promise<FilteredLogcat> {
  return invoke<FilteredLogcat>("set_logcat_filter", { id, filter });
}

/** Write the current, filtered view to a file. */
export function exportLogcat(
  id: string,
  path: string,
  format: ExportFormat = "text",
): Promise<ExportOutcome> {
  return invoke<ExportOutcome>("export_logcat", { id, path, format });
}

/**
 * Start a bug report. Resolves as soon as the device has been asked; watch
 * `bugreport-progress` and `bugreport-finished` for the rest. Returns the
 * destination path.
 */
export function captureBugreport(id: string, path: string): Promise<string> {
  return invoke<string>("capture_bugreport", { id, path });
}

/** `false` when nothing was running. See `BugreportOutcome.device_still_working`. */
export function cancelBugreport(id: string): Promise<boolean> {
  return invoke<boolean>("cancel_bugreport", { id });
}

/** A file name matching the shape `dumpstate` uses, for a save dialog. */
export function suggestBugreportFilename(id: string): Promise<string> {
  return invoke<string>("suggest_bugreport_filename", { id });
}

/** Crashes so far, plus whether the emulator can snapshot on the next one. */
export function listCrashes(id: string): Promise<CrashReport> {
  return invoke<CrashReport>("list_crashes", { id });
}

/* -------------------------------------------------------------------------- */
/* Event helpers                                                              */
/* -------------------------------------------------------------------------- */

/**
 * Listen for one device's log batches.
 *
 * One event carries many records, deliberately: a device logging thousands of
 * lines a second would melt the webview at one event per line. Append
 * `batch.records` in one state update rather than looping with a setter per
 * record.
 */
export function onLogBatch(
  deviceId: string,
  handler: (batch: LogBatch) => void,
): Promise<UnlistenFn> {
  return listen<LogBatch>(LOGS_EVENTS.logcatBatch, (event) => {
    if (event.payload.device_id === deviceId) handler(event.payload);
  });
}

export function onLogcatClosed(
  deviceId: string,
  handler: (closed: LogcatClosed) => void,
): Promise<UnlistenFn> {
  return listen<LogcatClosed>(LOGS_EVENTS.logcatClosed, (event) => {
    if (event.payload.device_id === deviceId) handler(event.payload);
  });
}

export function onLogcatConnection(
  deviceId: string,
  handler: (connection: LogcatConnection) => void,
): Promise<UnlistenFn> {
  return listen<LogcatConnection>(LOGS_EVENTS.logcatConnection, (event) => {
    if (event.payload.device_id === deviceId) handler(event.payload);
  });
}

export function onCrash(
  deviceId: string,
  handler: (crash: CrashEvent) => void,
): Promise<UnlistenFn> {
  return listen<CrashEvent>(LOGS_EVENTS.crash, (event) => {
    if (event.payload.device_id === deviceId) handler(event.payload);
  });
}

export function onBugreportProgress(
  deviceId: string,
  handler: (progress: BugreportProgress) => void,
): Promise<UnlistenFn> {
  return listen<BugreportProgress>(LOGS_EVENTS.bugreportProgress, (event) => {
    if (event.payload.device_id === deviceId) handler(event.payload);
  });
}

export function onBugreportFinished(
  deviceId: string,
  handler: (outcome: BugreportOutcome) => void,
): Promise<UnlistenFn> {
  return listen<BugreportOutcome>(LOGS_EVENTS.bugreportFinished, (event) => {
    if (event.payload.device_id === deviceId) handler(event.payload);
  });
}

/* -------------------------------------------------------------------------- */
/* Small helpers the UI would otherwise reinvent                              */
/* -------------------------------------------------------------------------- */

/** Bytes as a short human string, for the buffer-size readout. */
export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value < 10 ? value.toFixed(1) : Math.round(value)} ${units[unit]}`;
}

/** True when the buffer has lost history, so the UI can say so. */
export function hasDroppedLines(status: LogcatStatus): boolean {
  return status.dropped > 0;
}
