"use client";

/**
 * The fleet-operations store: clone, fan-out, capture and batch.
 *
 * These four surfaces cannot keep their state in a component. An inspector
 * section's body is unmounted the moment it is collapsed or the selection
 * moves, and a clone copies gigabytes while a recording runs for minutes — so a
 * component-scoped `useState` would drop a live operation the first time
 * somebody folded a section shut. Everything long-running therefore lives in
 * one module store, read through `useSyncExternalStore`, and the Tauri
 * subscriptions are installed once by whichever surface mounts first.
 *
 * Every reader gets four states, never two: `loading`, `empty`, `error` and
 * the data. A failed call is kept as a message the UI can name, never swallowed
 * into `console.error` — the production build strips that, which is exactly how
 * the old UI turned a failed device list into a cheerful "No emulators yet".
 */

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { captureDirectory } from "@/hooks/use-settings";
import { invokeList } from "@/lib/ipc";
import type {
  CaptureEntry,
  CaptureSettings,
  FleetScreenshot,
  Recording,
  RecordingOptions,
  Screenshot,
} from "@/types/capture";
import type { Device } from "@/types/device";
import type {
  BatchItem,
  BatchOperation,
  BatchProgress,
  BatchReport,
  BatchRequest,
  ClonePreflight,
  CloneProgress,
  FanOutPreflight,
  FanOutReport,
  InstanceChanged,
  InstanceRecord,
} from "@/types/fleet";

/* -------------------------------------------------------------------------
 * Errors
 * ---------------------------------------------------------------------- */

/**
 * The sentence to show for a rejected `invoke`.
 *
 * Every command in these subsystems rejects with `{ kind, message }`, and the
 * message always names what was attempted, on which device, and what the tool
 * said — so it is shown verbatim rather than replaced with a generic apology.
 */
export function describeError(error: unknown): string {
  if (typeof error === "string") return error;
  if (error && typeof error === "object") {
    const message = (error as { message?: unknown }).message;
    if (typeof message === "string" && message.length > 0) return message;
  }
  return String(error);
}

/** The typed `kind` of a rejection, when it carries one. */
function errorKind(error: unknown): string | null {
  if (error && typeof error === "object") {
    const kind = (error as { kind?: unknown }).kind;
    if (typeof kind === "string") return kind;
  }
  return null;
}

/* -------------------------------------------------------------------------
 * Timestamps
 * ---------------------------------------------------------------------- */

/**
 * Capture stamps are `YYYYMMDD-HHMMSS` in LOCAL time (`capture::TIMESTAMP_FORMAT`),
 * which `Date.parse` reads as NaN. Parsed here so a recording's clock and a
 * screenshot's time are real rather than "--:--".
 */
export function captureStampMs(
  stamp: string | null | undefined,
): number | null {
  if (!stamp) return null;
  const match = /^(\d{4})(\d{2})(\d{2})-(\d{2})(\d{2})(\d{2})$/.exec(stamp);
  if (!match) {
    const parsed = Date.parse(stamp);
    return Number.isNaN(parsed) ? null : parsed;
  }
  const [, y, mo, d, h, mi, s] = match;
  return new Date(
    Number(y),
    Number(mo) - 1,
    Number(d),
    Number(h),
    Number(mi),
    Number(s),
  ).getTime();
}

/* -------------------------------------------------------------------------
 * State
 * ---------------------------------------------------------------------- */

export interface BatchRun {
  batchId: string;
  kind: BatchOperation["kind"];
  /** The checkpoint name, when the operation carries one. */
  detail: string | null;
  deviceIds: string[];
  /** Rows in the order they were requested, so the list never reshuffles. */
  order: string[];
  items: Record<string, BatchItem>;
  finished: number;
  total: number;
  report: BatchReport | null;
  error: string | null;
  cancelling: boolean;
  done: boolean;
}

/** A capture step that failed, with what a retry runs again. */
export type CaptureFailure =
  | { action: "shot" | "fleet" | "list"; message: string }
  | { action: "record"; options: RecordingChoice; message: string }
  | { action: "stop"; recordingId: string; message: string };

/** What the user chose for a recording. */
export interface RecordingChoice {
  engine: NonNullable<RecordingOptions["engine"]>;
  /** `null` records until stopped. */
  durationSeconds: number | null;
}

/** A checkpoint step that replaces or removes data, before it is confirmed. */
export interface CheckpointRequest {
  device: Device;
  action: "restore" | "delete";
  name: string;
  /** What the user sees the checkpoint called. */
  label: string;
}

export interface OpsState {
  /** Latest clone progress per SOURCE device id. Terminal phases are kept. */
  clones: Record<string, CloneProgress>;
  clonePreflight: Record<string, ClonePreflight>;
  /** Every live instance the backend knows about, across every device. */
  instances: InstanceRecord[];
  instancesLoaded: boolean;
  /** The instance list could not be read. Shared: it is one list. */
  instancesError: string | null;
  /** A fan-out or stop that failed, per device. */
  instanceErrors: Record<string, string>;
  fanOutPreflight: Record<string, FanOutPreflight>;
  fanOutFailures: Record<string, string[]>;

  settings: CaptureSettings | null;
  settingsError: string | null;
  /** This session's screenshots, newest first, with thumbnails only. */
  shots: Screenshot[];
  fleetSet: FleetScreenshot | null;
  recordings: Recording[];
  /** Saved captures of every session, newest first. */
  history: CaptureEntry[];
  /** Keyed by device id, or `fleet`, or `recordings`. */
  captureError: Record<string, CaptureFailure>;

  batch: BatchRun | null;
  batchReportOpen: boolean;
  contactSheetOpen: boolean;
  /** The device a factory reset is being confirmed for, if any. */
  wipeTarget: Device | null;
  /** A checkpoint restore or delete waiting for its confirmation. */
  checkpointRequest: CheckpointRequest | null;

  /** Keyed work in flight, so a control can disable exactly itself. */
  busy: Record<string, boolean>;
  /** The polite live-region line. */
  announcement: string;
}

const EMPTY: OpsState = {
  clones: {},
  clonePreflight: {},
  instances: [],
  instancesLoaded: false,
  instancesError: null,
  instanceErrors: {},
  fanOutPreflight: {},
  fanOutFailures: {},
  settings: null,
  settingsError: null,
  shots: [],
  fleetSet: null,
  recordings: [],
  history: [],
  captureError: {},
  batch: null,
  batchReportOpen: false,
  contactSheetOpen: false,
  wipeTarget: null,
  checkpointRequest: null,
  busy: {},
  announcement: "",
};

let state: OpsState = EMPTY;
const listeners = new Set<() => void>();

function emit() {
  for (const listener of listeners) listener();
}

function set(patch: Partial<OpsState>) {
  state = { ...state, ...patch };
  emit();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

const snapshot = () => state;

/** The whole ops store. Re-renders on every change; prefer {@link useOps}. */
export function useOpsState(): OpsState {
  return useSyncExternalStore(subscribe, snapshot, snapshot);
}

/**
 * One field of the ops store. The component re-renders only when that field
 * changes, so a clone's progress events do not render every capture view.
 * `select` must return a field as it is, never a new object.
 */
export function useOps<T>(select: (state: OpsState) => T): T {
  const read = () => select(state);
  return useSyncExternalStore(subscribe, read, read);
}

/**
 * A non-reactive read, for a palette command's `enabled` and `hint`.
 *
 * Those run during the palette's own render, so they can read the store
 * directly — which keeps every command entry out of the registry's dependency
 * array and stops the whole command set being rebuilt on each progress tick.
 */
export function readOps(): OpsState {
  return state;
}

function setBusy(key: string, value: boolean) {
  const busy = { ...state.busy };
  if (value) busy[key] = true;
  else delete busy[key];
  set({ busy });
}

/** Announce to assistive tech. Identical consecutive text is de-duplicated. */
export function announce(text: string) {
  if (!text || text === state.announcement) return;
  set({ announcement: text });
}

/* -------------------------------------------------------------------------
 * Clone
 * ---------------------------------------------------------------------- */

export async function loadClonePreflight(deviceId: string): Promise<void> {
  setBusy(`clone.preflight:${deviceId}`, true);
  try {
    const preflight = await invoke<ClonePreflight>("clone_preflight", {
      deviceId,
    });
    set({ clonePreflight: { ...state.clonePreflight, [deviceId]: preflight } });
  } catch (error) {
    // A preflight that cannot run is reported through the clone slot, so the
    // section shows a named failure instead of a permanently empty measure.
    set({
      clones: {
        ...state.clones,
        [deviceId]: {
          sourceDeviceId: deviceId,
          newDeviceId: "",
          phase: "failed",
          copiedBytes: 0,
          totalBytes: 0,
          copiedFiles: 0,
          totalFiles: 0,
          percent: 0,
          currentFile: null,
          message: describeError(error),
        },
      },
    });
  } finally {
    setBusy(`clone.preflight:${deviceId}`, false);
  }
}

export async function startClone(
  deviceId: string,
  displayName: string | null,
): Promise<Device | null> {
  setBusy(`clone:${deviceId}`, true);
  // Seed a measuring row immediately: the first real event can be a second
  // away while the AVD is walked, and an action with no answer reads as broken.
  set({
    clones: {
      ...state.clones,
      [deviceId]: {
        sourceDeviceId: deviceId,
        newDeviceId: "",
        phase: "measuring",
        copiedBytes: 0,
        totalBytes: state.clonePreflight[deviceId]?.totals.bytes ?? 0,
        copiedFiles: 0,
        totalFiles: state.clonePreflight[deviceId]?.totals.files ?? 0,
        percent: 0,
        currentFile: null,
        message: null,
      },
    },
  });
  try {
    return await invoke<Device>("clone_device", {
      args: { deviceId, displayName: displayName || null },
    });
  } catch (error) {
    const current = state.clones[deviceId];
    set({
      clones: {
        ...state.clones,
        [deviceId]: {
          ...(current ?? {
            sourceDeviceId: deviceId,
            newDeviceId: "",
            copiedBytes: 0,
            totalBytes: 0,
            copiedFiles: 0,
            totalFiles: 0,
            percent: 0,
            currentFile: null,
          }),
          phase: errorKind(error) === "cancelled" ? "cancelled" : "failed",
          message: describeError(error),
        },
      },
    });
    return null;
  } finally {
    setBusy(`clone:${deviceId}`, false);
  }
}

export async function cancelClone(deviceId: string): Promise<void> {
  setBusy(`clone.cancel:${deviceId}`, true);
  try {
    await invoke<boolean>("cancel_clone", { deviceId });
  } catch {
    // Cancelling something that already finished is not a failure worth
    // showing; the terminal progress event is the answer either way.
  } finally {
    setBusy(`clone.cancel:${deviceId}`, false);
  }
}

/** Drop a finished clone row, so the section returns to its resting state. */
export function dismissClone(deviceId: string) {
  const clones = { ...state.clones };
  delete clones[deviceId];
  set({ clones });
}

/* -------------------------------------------------------------------------
 * Fan-out
 * ---------------------------------------------------------------------- */

async function refreshInstances(): Promise<void> {
  try {
    const instances = await invokeList<InstanceRecord>("list_instances", {
      deviceId: null,
    });
    set({ instances, instancesLoaded: true, instancesError: null });
  } catch (error) {
    set({ instancesLoaded: true, instancesError: describeError(error) });
  }
}

function setInstanceError(deviceId: string, message: string | null) {
  const instanceErrors = { ...state.instanceErrors };
  if (message) instanceErrors[deviceId] = message;
  else delete instanceErrors[deviceId];
  set({ instanceErrors });
}

export async function loadFanOutPreflight(
  deviceId: string,
  count: number,
): Promise<void> {
  try {
    const preflight = await invoke<FanOutPreflight>("fan_out_preflight", {
      deviceId,
      count,
    });
    set({
      fanOutPreflight: { ...state.fanOutPreflight, [deviceId]: preflight },
    });
  } catch (error) {
    setInstanceError(deviceId, describeError(error));
  }
}

export async function startFanOut(
  deviceId: string,
  count: number,
  forceUnlock = false,
): Promise<FanOutReport | null> {
  setBusy(`fanout:${deviceId}`, true);
  setInstanceError(deviceId, null);
  try {
    const report = await invoke<FanOutReport>("fan_out", {
      args: { deviceId, count, headless: false, forceUnlock },
    });
    set({
      fanOutFailures: {
        ...state.fanOutFailures,
        [deviceId]: report.failures,
      },
    });
    await refreshInstances();
    return report;
  } catch (error) {
    setInstanceError(deviceId, describeError(error));
    return null;
  } finally {
    setBusy(`fanout:${deviceId}`, false);
  }
}

export async function stopInstance(
  deviceId: string,
  instanceId: string,
): Promise<boolean> {
  setBusy(`instance:${instanceId}`, true);
  setInstanceError(deviceId, null);
  try {
    await invoke<string>("stop_instance", { instanceId });
    await refreshInstances();
    return true;
  } catch (error) {
    setInstanceError(deviceId, describeError(error));
    return false;
  } finally {
    setBusy(`instance:${instanceId}`, false);
  }
}

export async function stopAllInstances(deviceId: string): Promise<boolean> {
  setBusy(`instances.all:${deviceId}`, true);
  setInstanceError(deviceId, null);
  try {
    await invokeList<string>("stop_all_instances", { deviceId });
    await refreshInstances();
    return true;
  } catch (error) {
    setInstanceError(deviceId, describeError(error));
    return false;
  } finally {
    setBusy(`instances.all:${deviceId}`, false);
  }
}

/* -------------------------------------------------------------------------
 * Capture
 * ---------------------------------------------------------------------- */

const SHOT_HISTORY = 18;

async function loadCaptureSettings(): Promise<void> {
  try {
    const settings = await invoke<CaptureSettings>("capture_settings");
    set({ settings, settingsError: null });
  } catch (error) {
    set({ settingsError: describeError(error) });
  }
}

/** Read the saved captures again. Kept across restarts by the backend. */
export async function loadCaptureHistory(): Promise<void> {
  try {
    const history = await invokeList<CaptureEntry>("capture_history");
    set({ history });
    clearCaptureError("history");
  } catch (error) {
    setCaptureError("history", {
      action: "list",
      message: describeError(error),
    });
  }
}

function setCaptureError(key: string, failure: CaptureFailure) {
  set({ captureError: { ...state.captureError, [key]: failure } });
}

function clearCaptureError(key: string) {
  if (!state.captureError[key]) return;
  const captureError = { ...state.captureError };
  delete captureError[key];
  set({ captureError });
}

export async function takeScreenshot(
  deviceId: string,
): Promise<Screenshot | null> {
  if (state.busy[`shot:${deviceId}`]) return null;
  setBusy(`shot:${deviceId}`, true);
  clearCaptureError(deviceId);
  try {
    // A thumbnail, not the full picture: the preview reads the file itself.
    const shot = await invoke<Screenshot>("take_screenshot", {
      id: deviceId,
      options: {
        save: true,
        inline: false,
        thumbnail: true,
        directory: captureDirectory(),
      },
    });
    set({ shots: [shot, ...state.shots].slice(0, SHOT_HISTORY) });
    void loadCaptureHistory();
    return shot;
  } catch (error) {
    setCaptureError(deviceId, {
      action: "shot",
      message: describeError(error),
    });
    return null;
  } finally {
    setBusy(`shot:${deviceId}`, false);
  }
}

export async function takeFleetScreenshot(): Promise<FleetScreenshot | null> {
  if (state.busy["shot.fleet"]) return null;
  setBusy("shot.fleet", true);
  clearCaptureError("fleet");
  try {
    const set_ = await invoke<FleetScreenshot>("take_fleet_screenshot", {
      options: { save: true, thumbnail: true, directory: captureDirectory() },
    });
    set({ fleetSet: set_, contactSheetOpen: true });
    void loadCaptureHistory();
    return set_;
  } catch (error) {
    setCaptureError("fleet", {
      action: "fleet",
      message: describeError(error),
    });
    return null;
  } finally {
    setBusy("shot.fleet", false);
  }
}

export function openContactSheet() {
  if (state.fleetSet) set({ contactSheetOpen: true });
}

export function closeContactSheet() {
  set({ contactSheetOpen: false });
}

function isLiveRecording(recording: Recording): boolean {
  return (
    recording.state === "preparing" ||
    recording.state === "recording" ||
    recording.state === "finishing"
  );
}

export async function refreshRecordings(): Promise<void> {
  try {
    const before = state.recordings;
    const recordings = await invokeList<Recording>("recording_status");
    set({ recordings });
    clearCaptureError("recordings");
    // A recording that just ended has files to list.
    const ended = before.some(
      (old) =>
        isLiveRecording(old) &&
        recordings.some((now) => now.id === old.id && !isLiveRecording(now)),
    );
    if (ended) void loadCaptureHistory();
  } catch (error) {
    setCaptureError("recordings", {
      action: "list",
      message: describeError(error),
    });
  }
}

export async function startRecording(
  deviceId: string,
  choice: RecordingChoice = { engine: "adb", durationSeconds: null },
): Promise<Recording | null> {
  if (
    state.busy[`rec:${deviceId}`] ||
    state.recordings.some(
      (recording) =>
        recording.deviceId === deviceId && isLiveRecording(recording),
    )
  )
    return null;
  setBusy(`rec:${deviceId}`, true);
  clearCaptureError(deviceId);
  try {
    const recording = await invoke<Recording>("start_recording", {
      id: deviceId,
      options: {
        engine: choice.engine,
        durationSeconds: choice.durationSeconds,
        directory: captureDirectory(),
      },
    });
    set({
      recordings: [
        recording,
        ...state.recordings.filter((row) => row.id !== recording.id),
      ],
    });
    if (recording.state === "failed" && recording.error) {
      setCaptureError(deviceId, {
        action: "record",
        options: choice,
        message: describeError(recording.error),
      });
    }
    return recording;
  } catch (error) {
    setCaptureError(deviceId, {
      action: "record",
      options: choice,
      message: describeError(error),
    });
    return null;
  } finally {
    setBusy(`rec:${deviceId}`, false);
  }
}

export async function stopRecording(
  recordingId: string,
): Promise<Recording | null> {
  if (state.busy[`rec.stop:${recordingId}`]) return null;
  const existing = state.recordings.find(
    (recording) => recording.id === recordingId,
  );
  if (existing?.state === "finished" || existing?.state === "failed")
    return null;
  const errorKey = existing?.deviceId ?? "recordings";
  clearCaptureError(errorKey);
  setBusy(`rec.stop:${recordingId}`, true);
  try {
    const recording = await invoke<Recording>("stop_recording", {
      recordingId,
    });
    set({
      recordings: state.recordings.map((row) =>
        row.id === recording.id ? recording : row,
      ),
    });
    if (recording.state === "failed" && recording.error) {
      setCaptureError(errorKey, {
        action: "stop",
        recordingId,
        message: describeError(recording.error),
      });
    }
    void loadCaptureHistory();
    return recording;
  } catch (error) {
    setCaptureError(errorKey, {
      action: "stop",
      recordingId,
      message: describeError(error),
    });
    await refreshRecordings();
    return null;
  } finally {
    setBusy(`rec.stop:${recordingId}`, false);
  }
}

/** Run the step that failed for `key` again. */
export async function retryCapture(key: string): Promise<void> {
  const failure = state.captureError[key];
  if (!failure) return;
  clearCaptureError(key);
  switch (failure.action) {
    case "shot":
      await takeScreenshot(key);
      return;
    case "fleet":
      await takeFleetScreenshot();
      return;
    case "record":
      await startRecording(key, failure.options);
      return;
    case "stop":
      await stopRecording(failure.recordingId);
      return;
    case "list":
      await Promise.all([refreshRecordings(), loadCaptureHistory()]);
      return;
  }
}

/** The full picture of a saved screenshot, read when a preview opens. */
export function readCapture(path: string): Promise<string> {
  return invoke<string>("read_capture", { path });
}

/* -------------------------------------------------------------------------
 * Batch
 * ---------------------------------------------------------------------- */

function seedBatch(
  batchId: string,
  operation: BatchOperation,
  devices: Device[],
): BatchRun {
  const items: Record<string, BatchItem> = {};
  for (const device of devices) {
    items[device.id] = {
      deviceId: device.id,
      displayName: device.display_name,
      state: "pending",
      message: null,
    };
  }
  return {
    batchId,
    kind: operation.kind,
    detail: "name" in operation ? operation.name : null,
    deviceIds: devices.map((device) => device.id),
    order: devices.map((device) => device.id),
    items,
    finished: 0,
    total: devices.length,
    report: null,
    error: null,
    cancelling: false,
    done: false,
  };
}

export async function runBatch(
  operation: BatchOperation,
  devices: Device[],
): Promise<BatchReport | null> {
  if (devices.length === 0) return null;
  const batchId =
    globalThis.crypto?.randomUUID?.() ?? `batch-${Date.now().toString(36)}`;
  const run = seedBatch(batchId, operation, devices);
  set({ batch: run, batchReportOpen: true });

  const request: BatchRequest = {
    batchId,
    deviceIds: devices.map((device) => device.id),
    operation,
  };

  try {
    const report = await invoke<BatchReport>("run_batch", { request });
    const current = state.batch;
    if (current?.batchId !== batchId) return report;
    const items = { ...current.items };
    for (const item of report.items) items[item.deviceId] = item;
    set({
      batch: {
        ...current,
        items,
        report,
        finished: report.items.filter((item) => item.state !== "pending")
          .length,
        total: report.total,
        done: true,
      },
    });
    return report;
  } catch (error) {
    const current = state.batch;
    if (current?.batchId === batchId) {
      set({
        batch: {
          ...current,
          error: describeError(error),
          done: true,
        },
      });
    }
    return null;
  }
}

export async function cancelBatch(batchId: string): Promise<void> {
  const current = state.batch;
  if (current?.batchId === batchId) {
    set({ batch: { ...current, cancelling: true } });
  }
  try {
    await invoke<boolean>("cancel_batch", { batchId });
  } catch {
    // A batch that already finished cannot be cancelled; its report is the
    // answer and it is already on screen.
  }
}

export function openBatchReport() {
  if (state.batch) set({ batchReportOpen: true });
}

export function closeBatchReport() {
  set({ batchReportOpen: false });
}

/** Forget a finished batch, so the status bar returns to its resting state. */
export function dismissBatch() {
  set({ batch: null, batchReportOpen: false });
}

/* -------------------------------------------------------------------------
 * Factory reset
 * ---------------------------------------------------------------------- */

/**
 * Ask for a factory reset. The confirmation lives in the always-mounted host,
 * so the palette and the inspector open the same dialog and neither can arm an
 * erase without one.
 */
export function requestWipe(device: Device) {
  set({ wipeTarget: device });
}

export function closeWipe() {
  set({ wipeTarget: null });
}

/**
 * Ask before a checkpoint restore or delete. The confirmation lives in the
 * always-mounted host, so the palette and the section open the same dialog.
 */
export function requestCheckpoint(request: CheckpointRequest) {
  set({ checkpointRequest: request });
}

export function closeCheckpoint() {
  set({ checkpointRequest: null });
}

function applyBatchProgress(progress: BatchProgress) {
  const current = state.batch;
  if (!current || current.batchId !== progress.batchId) return;
  const items = { ...current.items };
  items[progress.deviceId] = {
    deviceId: progress.deviceId,
    displayName: progress.displayName,
    state: progress.state,
    message: progress.message,
  };
  const order = current.order.includes(progress.deviceId)
    ? current.order
    : [...current.order, progress.deviceId];
  set({
    batch: {
      ...current,
      items,
      order,
      finished: progress.finished,
      total: progress.total || current.total,
    },
  });
}

/* -------------------------------------------------------------------------
 * Runtime — subscriptions, installed once
 * ---------------------------------------------------------------------- */

let mounted = 0;
let teardown: (() => void) | null = null;

function install(): () => void {
  const unlisteners: Array<Promise<() => void>> = [
    listen<CloneProgress>("fleet-clone-progress", (event) => {
      const progress = event.payload;
      set({
        clones: { ...state.clones, [progress.sourceDeviceId]: progress },
      });
    }),
    listen<BatchProgress>("fleet-batch-progress", (event) => {
      applyBatchProgress(event.payload);
    }),
    listen<InstanceChanged>("fleet-instance-changed", (event) => {
      const { instance, running } = event.payload;
      const rest = state.instances.filter(
        (row) => row.instanceId !== instance.instanceId,
      );
      set({ instances: running ? [...rest, instance] : rest });
    }),
  ];

  void refreshInstances();
  void loadCaptureSettings();
  void refreshRecordings();
  void loadCaptureHistory();
  void invokeList<string>("batches_in_flight")
    .then((ids) => {
      // A reopened window rejoins a batch it never started: the id is enough,
      // because every progress event carries the row and the totals.
      const id = ids[0];
      if (!id || state.batch) return;
      set({
        batch: {
          batchId: id,
          kind: "start",
          detail: null,
          deviceIds: [],
          order: [],
          items: {},
          finished: 0,
          total: 0,
          report: null,
          error: null,
          cancelling: false,
          done: false,
        },
      });
    })
    .catch(() => {
      // Nothing to rejoin is the common case and is not an error.
    });

  return () => {
    for (const pending of unlisteners) {
      void pending.then((unlisten) => unlisten()).catch(() => {});
    }
  };
}

/**
 * Install the ops subscriptions for as long as any surface needs them.
 *
 * Mounted by the status-bar host, which is on screen for the whole session, so
 * a clone or a batch keeps streaming while its inspector section is collapsed.
 */
export function useOpsRuntime() {
  useEffect(() => {
    mounted += 1;
    if (mounted === 1) teardown = install();
    return () => {
      mounted -= 1;
      if (mounted === 0) {
        teardown?.();
        teardown = null;
      }
    };
  }, []);

  // Recordings have no event of their own, so they are polled — but only while
  // one is actually live, never on a timer that runs all session.
  const live = useOps((ops) => ops.recordings.some(isLiveRecording));

  useEffect(() => {
    if (!live) return;
    const id = window.setInterval(() => void refreshRecordings(), 1000);
    return () => window.clearInterval(id);
  }, [live]);
}

/* -------------------------------------------------------------------------
 * Selectors
 * ---------------------------------------------------------------------- */

/** Every live instance of one device, primary first. */
export function useDeviceInstances(deviceId: string | null): InstanceRecord[] {
  const instances = useOps((ops) => ops.instances);
  return useMemo(
    () =>
      instances
        .filter((row) => row.deviceId === deviceId)
        .sort((a, b) => a.index - b.index),
    [instances, deviceId],
  );
}

/** This session's screenshots of one device, newest first. */
export function useDeviceShots(deviceId: string | null): Screenshot[] {
  const shots = useOps((ops) => ops.shots);
  return useMemo(
    () => shots.filter((shot) => shot.deviceId === deviceId),
    [shots, deviceId],
  );
}

/** The saved captures of one device, newest first, from every session. */
export function useDeviceHistory(deviceId: string | null): CaptureEntry[] {
  const history = useOps((ops) => ops.history);
  return useMemo(
    () => history.filter((entry) => entry.deviceId === deviceId),
    [history, deviceId],
  );
}

/** The live recording for one device, if there is one. */
export function useDeviceRecording(deviceId: string | null): Recording | null {
  const recordings = useOps((ops) => ops.recordings);
  return useMemo(
    () =>
      recordings.find(
        (recording) =>
          recording.deviceId === deviceId && isLiveRecording(recording),
      ) ?? null,
    [recordings, deviceId],
  );
}

/** The newest recording of one device that has ended, if there is one. */
export function useLastRecording(deviceId: string | null): Recording | null {
  const recordings = useOps((ops) => ops.recordings);
  return useMemo(
    () =>
      recordings.find(
        (recording) =>
          recording.deviceId === deviceId && !isLiveRecording(recording),
      ) ?? null,
    [recordings, deviceId],
  );
}

/** A one-second tick, running only while something is genuinely elapsing. */
export function useSecondTicker(active: boolean): number {
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    if (!active) return;
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [active]);

  return now;
}
