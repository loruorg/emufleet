/**
 * Types for screenshots and screen recording.
 *
 * These mirror the serde shapes in `src-tauri/src/capture/`. Every key here is
 * pinned by a Rust test that asserts the exact JSON, so a rename on either side
 * is a failing test rather than an `undefined` at runtime.
 *
 * Two things to know before using any of it.
 *
 * **A device id, never a serial.** Every command takes the `id` from
 * `devices.json`. The backend turns that into a serial and then proves the
 * emulator on that console port is still the AVD the record names, because a
 * console port is a lease the pool re-issues as soon as a device stops. Skipping
 * that check would mean a screenshot of somebody else's screen presented under
 * this device's name, and nothing in the image would give it away.
 *
 * **Errors are typed.** Every command rejects with a {@link CaptureError}, not a
 * string, so the UI can tell "that port belongs to another emulator now" from
 * "the device did not answer" and offer the right next step for each.
 */

/* -------------------------------------------------------------------------- */
/* Errors                                                                     */
/* -------------------------------------------------------------------------- */

/**
 * Why a capture failed. The one worth branching on is `refused`: the tool ran
 * and said no, and its own words are in the message. Everything else means the
 * capture never happened.
 */
export type CaptureErrorKind =
  /** No Android SDK, so there is no adb and no emulator to talk to. */
  | "noSdk"
  /** The device is not in the catalog, or is not running. */
  | "notRunning"
  /** The console port now belongs to a different emulator. Nothing was done. */
  | "wrongDevice"
  /** Nothing answered: no transport, no console. */
  | "unreachable"
  /** The tool ran and refused; its own text is in `message`. */
  | "refused"
  /** No answer inside the deadline. */
  | "timeout"
  /** Host-side filesystem trouble: the output folder, writing the file. */
  | "io"
  /** A value was rejected before anything was spawned. */
  | "rejected"
  /** This emulator build or Android version cannot do it. */
  | "unsupported"
  /** Something is already recording that cannot be recorded twice. */
  | "busy"
  /** No such recording. */
  | "notFound";

/**
 * A capture failure. `message` always names what was attempted, on which
 * device, and what the tool said — that triple is enforced by construction in
 * Rust, so it is safe to show verbatim.
 */
export interface CaptureError {
  kind: CaptureErrorKind;
  message: string;
}

/** Narrow an unknown rejection from `invoke` to a {@link CaptureError}. */
export function isCaptureError(value: unknown): value is CaptureError {
  return (
    typeof value === "object" &&
    value !== null &&
    typeof (value as CaptureError).kind === "string" &&
    typeof (value as CaptureError).message === "string"
  );
}

/**
 * True when retrying the same action could plausibly work. A reused console
 * port or a rejected argument will fail again in exactly the same way, so
 * offering a retry for those is a false promise.
 */
export function isWorthRetrying(error: CaptureError): boolean {
  return (
    error.kind === "timeout" ||
    error.kind === "unreachable" ||
    error.kind === "refused"
  );
}

/* -------------------------------------------------------------------------- */
/* Screenshots                                                                */
/* -------------------------------------------------------------------------- */

/**
 * Which path takes the picture.
 *
 * - `adb` — `adb exec-out screencap -p`. The default. The bytes come back in
 *   hand and are validated against the PNG signature and the `IEND` trailer, so
 *   a failed capture is caught rather than saved as a broken `.png`.
 * - `console` — the emulator console's `screenrecord screenshot`. Only for a
 *   device whose adb transport is down but whose console still answers: it
 *   answers `OK` whether or not it wrote anything, and it answers before it has
 *   written, so the backend has to watch the folder to find out what happened.
 */
export type ScreenshotSource = "adb" | "console";

/** Everything optional about taking a screenshot. */
export interface ScreenshotOptions {
  source?: ScreenshotSource;
  /**
   * A physical display id from `dumpsys SurfaceFlinger --display-id`; omit for
   * the primary display. An id that does not exist is reported as an error even
   * though adb exits 0 for it.
   */
  displayId?: number | null;
  /** Absolute path of the folder to write into. Omit for the default. */
  directory?: string | null;
  /** Write the PNG to disk under a timestamped name that never overwrites. */
  save?: boolean;
  /** Also return the image as a `data:` URL, ready for an `<img src>`. */
  inline?: boolean;
  /** Also return a small copy as a `data:` URL, for lists and frames. */
  thumbnail?: boolean;
}

/** One captured screenshot. */
export interface Screenshot {
  deviceId: string;
  deviceLabel: string;
  serial: string;
  source: ScreenshotSource;
  /** Local time as `YYYYMMDD-HHMMSS`, the same stamp the filename carries. */
  capturedAt: string;
  bytes: number;
  /** Read out of the PNG's own `IHDR`, so it costs no decoding. */
  width: number | null;
  height: number | null;
  /** Where it was written, when `save` was set. */
  path: string | null;
  /** `data:image/png;base64,…`, when `inline` was set. */
  dataUrl: string | null;
  /** A copy at most 480 pixels on its longest side, when `thumbnail` was set. */
  thumbnailUrl: string | null;
}

/** A device that could not be photographed, kept beside the ones that could. */
export interface ScreenshotFailure {
  deviceId: string;
  deviceLabel: string;
  error: CaptureError;
}

/**
 * A fleet capture. Every device asked about is accounted for in exactly one of
 * `shots` or `failures` — one device failing never removes another's picture
 * from the set.
 *
 * Images are written to disk and returned as paths, never inline: twenty
 * screenshots as base64 would be tens of megabytes in a single reply.
 */
export interface FleetScreenshot {
  directory: string;
  /** One timestamp shared by every file in the set. */
  capturedAt: string;
  shots: Screenshot[];
  failures: ScreenshotFailure[];
  /** `shots.length + failures.length`. */
  attempted: number;
}

/* -------------------------------------------------------------------------- */
/* Recording                                                                  */
/* -------------------------------------------------------------------------- */

/**
 * Which recorder does the work. See {@link EngineFacts} for the measured
 * differences; the UI should read those rather than hard-coding any of this.
 */
export type RecordingEngine = "adb" | "console";

/** Where an engine's file first appears. `device` files have to be pulled. */
export type WriteSide = "device" | "host";

/** What one engine can actually do, as measured against a real emulator. */
export interface EngineFacts {
  engine: RecordingEngine;
  /** `mp4` for adb, `webm` for the console. */
  extension: string;
  writeSide: WriteSide;
  /** The console's webm carries an audio track; adb's mp4 is silent. */
  recordsAudio: boolean;
  /** adb ran two recordings on one device at once; the console refuses. */
  concurrentPerDevice: boolean;
  /** adb works on a physical device too; the console is emulator only. */
  worksOnHardware: boolean;
  /** Bits per second, from each engine's own help. */
  defaultBitRate: number;
  /** A fixed ceiling, or `null` for adb, whose real limit is probed per device. */
  maxTimeLimitSeconds: number | null;
  supportsSize: boolean;
  supportsFps: boolean;
  supportsDisplay: boolean;
  /** adb's `--bugreport` timestamp overlay. */
  supportsOverlay: boolean;
}

/**
 * What one invocation of `screenrecord` will accept as a time limit, read from
 * the device's own help rather than assumed.
 *
 * An adjacently-tagged union: `removable` carries **no** `seconds` key at all.
 */
export type TimeLimit =
  /** The help says the limit can be removed. One invocation, any length. */
  | { kind: "removable" }
  /** The help says `Default / maximum is N`; anything longer must be chained. */
  | { kind: "hardCap"; seconds: number }
  /** The help could not be read. Treated as a cap, because that is the safe way to be wrong. */
  | { kind: "assumed"; seconds: number };

/** The longest single invocation a limit allows, or `null` for no limit. */
export function timeLimitCeiling(limit: TimeLimit): number | null {
  return limit.kind === "removable" ? null : limit.seconds;
}

/** What a device's own `screenrecord --help` says it can do. */
export interface ScreenrecordFacts {
  /** `"1.4"`, from `Android screenrecord v1.4.`. */
  version: string | null;
  timeLimit: TimeLimit;
  /**
   * Every long flag the help lists. A floor rather than a contract:
   * `--output-format` is absent from v1.4's help and the binary still accepts
   * it, so a missing flag is a reason to warn, never to refuse.
   */
  flags: string[];
}

/** Why a recording was split into more than one file. */
export type ChainReason =
  /** One invocation covers it. */
  | "notChained"
  /** The device will not accept a time limit that long. */
  | "deviceCap"
  /** There is no end time, so segments repeat until stopped. */
  | "openEnded";

/**
 * How a requested recording maps onto invocations.
 *
 * Chaining is not free: a segment boundary costs roughly two to three seconds
 * of dead time while the encoder restarts and the muxer finalises. When
 * `chained` is true, say so — the user is getting several files with small gaps
 * between them, not one continuous take.
 */
export interface SegmentPlan {
  /** The `--time-limit` for each planned invocation, in order. */
  segments: number[];
  /** Keep starting further segments of the last length until stopped. */
  repeat: boolean;
  chained: boolean;
  reason: ChainReason;
  /** The ceiling that produced this plan. */
  segmentCeiling: number | null;
}

/** Total seconds, or `null` for an open-ended recording. */
export function plannedSeconds(plan: SegmentPlan): number | null {
  if (plan.repeat) return null;
  return plan.segments.reduce((total, seconds) => total + seconds, 0);
}

/**
 * What `--verbose` reported when the encoder stopped.
 *
 * `frames` is usually far lower than `seconds × 60`, and that is correct rather
 * than a fault: `screenrecord` encodes a frame only when the screen changes, so
 * a still device produces a handful of frames for a recording that really did
 * run the whole time. Worth showing, because it is the single most confusing
 * thing about the output.
 */
export interface EncoderSummary {
  frames: number;
  seconds: number;
}

/** Where a recording is in its life. */
export type RecordingState =
  "preparing" | "recording" | "finishing" | "finished" | "failed";

/** True while a recording is still going. */
export function isLive(state: RecordingState): boolean {
  return (
    state === "preparing" || state === "recording" || state === "finishing"
  );
}

/** One finished file. */
export interface RecordingFile {
  /** 1-based, matching the `partNN` in the filename. */
  index: number;
  path: string;
  bytes: number;
  /** The `--time-limit` this segment was given. */
  requestedSeconds: number;
  /** adb only; the console prints no summary. */
  encoder: EncoderSummary | null;
}

/** A recording, live or finished. This is the shape to poll. */
export interface Recording {
  id: string;
  deviceId: string;
  deviceLabel: string;
  /** The AVD the console confirmed was on this port when recording began. */
  avdName: string;
  serial: string;
  engine: RecordingEngine;
  state: RecordingState;
  /** `YYYYMMDD-HHMMSS`, shared by every file in this recording. */
  startedAt: string;
  directory: string;
  plan: SegmentPlan;
  /** What the device's own help said. `null` for the console engine. */
  facts: ScreenrecordFacts | null;
  files: RecordingFile[];
  /** The geometry `--verbose` reported when the first segment started. */
  width: number | null;
  height: number | null;
  /** Set when `state` is `failed`. */
  error: CaptureError | null;
}

/** Bytes on disk across every file of a recording. */
export function recordingBytes(recording: Recording): number {
  return recording.files.reduce((total, file) => total + file.bytes, 0);
}

/** Everything optional about starting a recording. */
export interface RecordingOptions {
  /** Omit for `adb`. */
  engine?: RecordingEngine | null;
  /** Omit to record until `stopRecording` is called. */
  durationSeconds?: number | null;
  /** Both or neither. */
  width?: number | null;
  height?: number | null;
  /** Bits per second. Omit for the engine's own default. */
  bitRate?: number | null;
  /** Console only; adb's screenrecord has no frame-rate setting. */
  fps?: number | null;
  /** `--display-id` for adb, `--display` for the console. */
  displayId?: number | null;
  /** adb only: overlay a timestamp and other debug information. */
  overlayDebugInfo?: boolean;
  /** Absolute path of the folder to write into. */
  directory?: string | null;
}

/* -------------------------------------------------------------------------- */
/* Settings                                                                   */
/* -------------------------------------------------------------------------- */

/** The values a new recording starts from. */
export interface RecordingDefaults {
  engine: RecordingEngine;
  timeLimitSeconds: number;
  maxTotalSeconds: number;
  /** How long one segment of an open-ended recording lasts. */
  openSegmentSeconds: number;
}

/** The ceilings the UI should bound its own length input by. */
export interface RecordingLimits {
  maxTotalSeconds: number;
  /** The console's own `Default/maximum is 180`. */
  consoleMaxSeconds: number;
  /** The historic adb ceiling, still in force on older Android builds. */
  historicCapSeconds: number;
}

/** Everything the capture UI needs to render its defaults, in one call. */
export interface CaptureSettings {
  screenshotDir: string;
  recordingDir: string;
  /** `screencap -p` only ever produces PNG. */
  screenshotExtension: string;
  defaultEngine: RecordingEngine;
  engines: EngineFacts[];
  recordingDefaults: RecordingDefaults;
  recordingLimits: RecordingLimits;
  /** What a filename will look like, so the UI need not rebuild the rules. */
  exampleScreenshotName: string;
  exampleRecordingName: string;
  /** False when there is no SDK, in which case none of this can run. */
  sdkPresent: boolean;
}

/** The facts for one engine, or `undefined` if the backend stopped sending it. */
export function factsFor(
  settings: CaptureSettings,
  engine: RecordingEngine,
): EngineFacts | undefined {
  return settings.engines.find((facts) => facts.engine === engine);
}

/* -------------------------------------------------------------------------- */
/* History                                                                    */
/* -------------------------------------------------------------------------- */

/** One saved capture, kept across restarts. `capture_history()`. */
export type CaptureEntry =
  | {
      kind: "screenshot";
      deviceId: string;
      deviceLabel: string;
      /** `YYYYMMDD-HHMMSS`, local time. */
      capturedAt: string;
      path: string;
      bytes: number;
      width: number | null;
      height: number | null;
    }
  | {
      kind: "recording";
      deviceId: string;
      deviceLabel: string;
      startedAt: string;
      engine: RecordingEngine;
      /** The files that still exist, in segment order. */
      files: string[];
      bytes: number;
    };

/* -------------------------------------------------------------------------- */
/* Command signatures                                                         */
/* -------------------------------------------------------------------------- */

/**
 * The six commands, with the argument names Tauri expects.
 *
 * ```ts
 * const shot = await invoke<Screenshot>("take_screenshot", {
 *   id: device.id,
 *   options: { save: true, inline: true },
 * });
 * ```
 */
export interface CaptureCommands {
  /** `take_screenshot(id, options?)` */
  take_screenshot: { id: string; options?: ScreenshotOptions };
  /** `take_fleet_screenshot(ids?, options?)`; omit `ids` for every running device. */
  take_fleet_screenshot: { ids?: string[]; options?: ScreenshotOptions };
  /** `start_recording(id, options?)`; returns as soon as it is under way. */
  start_recording: { id: string; options?: RecordingOptions };
  /** `stop_recording(recordingId)`; waits for the last file to land. */
  stop_recording: { recordingId: string };
  /** `recording_status()`; live recordings first. */
  recording_status: Record<string, never>;
  /** `capture_settings()` */
  capture_settings: Record<string, never>;
  /** `capture_history()`; newest first, files that still exist. */
  capture_history: Record<string, never>;
}
