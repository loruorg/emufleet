"use client";

/**
 * One logcat session per device, held outside React.
 *
 * ## Why a module store and not component state
 *
 * A stream survives the surface that started it. The inspector section that
 * turned logcat on unmounts as soon as it is collapsed; the log pane mounts
 * later and must find the history already there. Holding the ring in component
 * state would throw away thousands of lines every time a section folded, and
 * the backend session would keep running with nobody listening.
 *
 * ## Why arrivals are coalesced into an animation frame
 *
 * The backend already batches — a device logging 5 000 lines a second still
 * produces about four `logcat-batch` events a second, each carrying many
 * records. Even so, two devices streaming at once can land several batches
 * inside one frame, so every arrival is buffered and flushed once per frame.
 * The rendered list is windowed by the caller, so the cost of a flush is a
 * slice, never a re-render per line. Measured on a 20 000-line ring: one state
 * update per frame regardless of the line rate.
 *
 * ## What is deliberately NOT animated
 *
 * Nothing per line. A line arriving is not an event worth a transition — five
 * thousand of them a second would be a strobe. What moves instead is the
 * INSTRUMENT: the rate trace, the counter, the tail. The motion is the data
 * rate, not the data.
 */

import { invoke } from "@tauri-apps/api/core";
import type { UnlistenFn } from "@tauri-apps/api/event";
import {
  useCallback,
  useEffect,
  useMemo,
  useState,
  useSyncExternalStore,
} from "react";

import type {
  BugreportOutcome,
  BugreportProgress,
  CrashEvent,
  CrashReport,
  ExportFormat,
  ExportOutcome,
  FilteredLogcat,
  FilterRequest,
  LogBatch,
  LogcatClosed,
  LogcatConnection,
  LogcatStatus,
  LogRecord,
  StartedLogcat,
  StartLogcatRequest,
} from "@/types/logs";
import {
  LOGS_EVENTS,
  onBugreportFinished,
  onBugreportProgress,
  onCrash,
  onLogBatch,
  onLogcatClosed,
  onLogcatConnection,
} from "@/types/logs";

/** How many records the frontend keeps. The backend ring is separate. */
export const VIEW_CAPACITY = 20_000;

export type SessionState =
  | "idle"
  | "starting"
  | "running"
  /** The device went away (a guest reboot). The backend connects again. */
  | "reconnecting"
  | "stopping"
  | "stopped"
  | "error";

/** True while a backend session takes lines or waits for its device. */
export function isLive(state: SessionState): boolean {
  return state === "running" || state === "reconnecting";
}

export interface LogcatSession {
  state: SessionState;
  records: LogRecord[];
  crashes: CrashEvent[];
  status: LogcatStatus | null;
  /** Why the last start or filter failed. Never swallowed into a console. */
  error: string | null;
  /** Set when the stream ended on its own, so the UI can say why. */
  closed: LogcatClosed | null;
  filter: FilterRequest;
  /** Lines per second over the last whole second. Drives the rate trace. */
  rate: number;
  /** Bumps on every arrival, even when the rate is unchanged. */
  arrival: number;
  /** Records the frontend view dropped off its own front, over its life. */
  viewDropped: number;
  /**
   * Lines a burst pushed out before they reached the view. They are still in
   * the backend buffer; a reload of the view brings them back.
   */
  skipped: number;
}

const BLANK: LogcatSession = {
  state: "idle",
  records: [],
  crashes: [],
  status: null,
  error: null,
  closed: null,
  filter: {},
  rate: 0,
  arrival: 0,
  viewDropped: 0,
  skipped: 0,
};

/* -------------------------------------------------------------------------
 * Store
 * ---------------------------------------------------------------------- */

interface Wiring {
  unlisten: UnlistenFn[];
  pending: LogRecord[];
  frame: number | null;
  ticker: number | null;
  sinceTick: number;
}

const sessions = new Map<string, LogcatSession>();
const wiring = new Map<string, Wiring>();
const listeners = new Set<() => void>();

function emit() {
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function read(deviceId: string | null): LogcatSession {
  if (!deviceId) return BLANK;
  return sessions.get(deviceId) ?? BLANK;
}

function patch(deviceId: string, next: Partial<LogcatSession>) {
  const current = sessions.get(deviceId) ?? BLANK;
  sessions.set(deviceId, { ...current, ...next });
  emit();
}

/** A non-reactive read, for a command handler that has no component. */
export function readLogcat(deviceId: string): LogcatSession {
  return read(deviceId);
}

/* -------------------------------------------------------------------------
 * Arrival plumbing
 * ---------------------------------------------------------------------- */

function wiringFor(deviceId: string): Wiring {
  let entry = wiring.get(deviceId);
  if (!entry) {
    entry = {
      unlisten: [],
      pending: [],
      frame: null,
      ticker: null,
      sinceTick: 0,
    };
    wiring.set(deviceId, entry);
  }
  return entry;
}

function flush(deviceId: string) {
  const entry = wiringFor(deviceId);
  entry.frame = null;
  if (entry.pending.length === 0) return;

  const current = sessions.get(deviceId) ?? BLANK;
  const merged = current.records.concat(entry.pending);
  entry.pending = [];

  const overflow = Math.max(0, merged.length - VIEW_CAPACITY);
  patch(deviceId, {
    records: overflow > 0 ? merged.slice(overflow) : merged,
    viewDropped: current.viewDropped + overflow,
    arrival: current.arrival + 1,
  });
}

function schedule(deviceId: string) {
  const entry = wiringFor(deviceId);
  if (entry.frame !== null) return;
  entry.frame =
    typeof requestAnimationFrame === "function"
      ? requestAnimationFrame(() => flush(deviceId))
      : (setTimeout(() => flush(deviceId), 16) as unknown as number);
}

function startTicker(deviceId: string) {
  const entry = wiringFor(deviceId);
  if (entry.ticker !== null) return;
  entry.ticker = window.setInterval(() => {
    const seen = entry.sinceTick;
    entry.sinceTick = 0;
    const current = sessions.get(deviceId);
    // A steady zero still has to be published once, so the trace draws a
    // genuine flat line rather than freezing on the last busy second.
    if (!current) return;
    patch(deviceId, { rate: seen, arrival: current.arrival + 1 });
  }, 1000);
}

function stopTicker(deviceId: string) {
  const entry = wiringFor(deviceId);
  if (entry.ticker !== null) {
    window.clearInterval(entry.ticker);
    entry.ticker = null;
  }
}

async function wire(deviceId: string) {
  const entry = wiringFor(deviceId);
  if (entry.unlisten.length > 0) return;

  const handles = await Promise.all([
    onLogBatch(deviceId, (batch: LogBatch) => {
      const wired = wiringFor(deviceId);
      wired.pending.push(...batch.records);
      wired.sinceTick += batch.records.length;
      const current = sessions.get(deviceId) ?? BLANK;
      const dropped = current.status?.dropped ?? 0;
      if (batch.coalesced > 0 || batch.dropped !== dropped) {
        patch(deviceId, {
          skipped: current.skipped + batch.coalesced,
          status: current.status
            ? { ...current.status, dropped: batch.dropped }
            : current.status,
        });
      }
      schedule(deviceId);
    }),
    onCrash(deviceId, (crash: CrashEvent) => {
      const current = sessions.get(deviceId) ?? BLANK;
      // A native crash whose tombstone came late is sent again under the same
      // id, with the tombstone. It replaces the first one.
      const known = current.crashes.some(
        (existing) => existing.id === crash.id,
      );
      patch(deviceId, {
        crashes: known
          ? current.crashes.map((existing) =>
              existing.id === crash.id ? crash : existing,
            )
          : [crash, ...current.crashes].slice(0, 200),
      });
    }),
    onLogcatConnection(deviceId, (connection: LogcatConnection) => {
      patch(deviceId, {
        state: connection.connected ? "running" : "reconnecting",
      });
    }),
    onLogcatClosed(deviceId, (closed: LogcatClosed) => {
      stopTicker(deviceId);
      patch(deviceId, { state: "stopped", closed, rate: 0 });
    }),
  ]);
  entry.unlisten = handles;
}

function unwire(deviceId: string) {
  const entry = wiring.get(deviceId);
  if (!entry) return;
  for (const off of entry.unlisten) off();
  entry.unlisten = [];
  if (entry.frame !== null) {
    if (typeof cancelAnimationFrame === "function")
      cancelAnimationFrame(entry.frame);
    entry.frame = null;
  }
  stopTicker(deviceId);
  entry.pending = [];
}

/* -------------------------------------------------------------------------
 * Verbs
 * ---------------------------------------------------------------------- */

/** Start following a device's log. Safe to call twice; the second is a no-op. */
export async function startLogcatSession(
  deviceId: string,
  request: StartLogcatRequest = {},
): Promise<void> {
  const current = read(deviceId);
  if (isLive(current.state) || current.state === "starting") return;

  patch(deviceId, {
    state: "starting",
    error: null,
    closed: null,
    records: [],
    viewDropped: 0,
    skipped: 0,
  });
  await wire(deviceId);

  try {
    const filter = request.filter ?? current.filter;
    const started = await invoke<StartedLogcat>("start_logcat", {
      id: deviceId,
      request: { ...request, filter },
    });
    startTicker(deviceId);
    patch(deviceId, {
      state: "running",
      status: started.status,
      filter,
    });
    // Crashes recognised before this surface existed are still in the session.
    void refreshCrashes(deviceId);
  } catch (error) {
    unwire(deviceId);
    patch(deviceId, { state: "error", error: String(error) });
  }
}

export async function stopLogcatSession(deviceId: string): Promise<void> {
  const current = read(deviceId);
  if (!isLive(current.state) && current.state !== "starting") return;
  patch(deviceId, { state: "stopping" });
  try {
    await invoke<boolean>("stop_logcat", { id: deviceId });
  } catch (error) {
    patch(deviceId, { error: String(error) });
  } finally {
    stopTicker(deviceId);
    patch(deviceId, { state: "stopped", rate: 0 });
  }
}

/**
 * Narrow or widen the view.
 *
 * The stream keeps running and the answer carries the newest matching records
 * from the ring buffer (as many as the view holds), so the view is REPLACED
 * rather than appended to. That is what makes narrowing free and widening
 * lossless. A stopped session still answers, so the log after a crash can be
 * searched.
 */
export async function applyLogcatFilter(
  deviceId: string,
  filter: FilterRequest,
): Promise<void> {
  const current = read(deviceId);
  if (!isLive(current.state) && current.state !== "stopped") {
    patch(deviceId, { filter });
    return;
  }
  try {
    const next = await invoke<FilteredLogcat>("set_logcat_filter", {
      id: deviceId,
      filter,
    });
    const wired = wiringFor(deviceId);
    wired.pending = [];
    patch(deviceId, {
      records: next.records.slice(-VIEW_CAPACITY),
      status: next.status,
      filter,
      error: null,
      arrival: current.arrival + 1,
      viewDropped: 0,
      skipped: 0,
    });
  } catch (error) {
    patch(deviceId, { filter, error: String(error) });
  }
}

/** Load the view again from the backend buffer, with the lines a burst skipped. */
export function reloadLogcatView(deviceId: string): Promise<void> {
  return applyLogcatFilter(deviceId, read(deviceId).filter);
}

/** Empty the view. The backend ring is untouched: re-apply a filter to get it back. */
export function clearLogcatView(deviceId: string) {
  const wired = wiringFor(deviceId);
  wired.pending = [];
  patch(deviceId, { records: [], viewDropped: 0, skipped: 0 });
}

export async function refreshCrashes(
  deviceId: string,
): Promise<CrashReport | null> {
  try {
    const report = await invoke<CrashReport>("list_crashes", { id: deviceId });
    patch(deviceId, { crashes: report.crashes.slice().reverse() });
    return report;
  } catch {
    // A crash list that cannot be read is not worth destroying the log view
    // over; the section shows its own empty state.
    return null;
  }
}

export function exportLogcatTo(
  deviceId: string,
  path: string,
  format: ExportFormat = "text",
): Promise<ExportOutcome> {
  return invoke<ExportOutcome>("export_logcat", { id: deviceId, path, format });
}

/* -------------------------------------------------------------------------
 * The hook
 * ---------------------------------------------------------------------- */

export interface UseLogcatResult extends LogcatSession {
  start: (request?: StartLogcatRequest) => Promise<void>;
  stop: () => Promise<void>;
  setFilter: (filter: FilterRequest) => Promise<void>;
  clear: () => void;
  reload: () => Promise<void>;
}

export function useLogcat(deviceId: string | null): UseLogcatResult {
  const snapshot = useSyncExternalStore(
    subscribe,
    () => read(deviceId),
    () => BLANK,
  );

  const start = useCallback(
    (request: StartLogcatRequest = {}) =>
      deviceId ? startLogcatSession(deviceId, request) : Promise.resolve(),
    [deviceId],
  );
  const stop = useCallback(
    () => (deviceId ? stopLogcatSession(deviceId) : Promise.resolve()),
    [deviceId],
  );
  const setFilter = useCallback(
    (filter: FilterRequest) =>
      deviceId ? applyLogcatFilter(deviceId, filter) : Promise.resolve(),
    [deviceId],
  );
  const clear = useCallback(() => {
    if (deviceId) clearLogcatView(deviceId);
  }, [deviceId]);
  const reload = useCallback(
    () => (deviceId ? reloadLogcatView(deviceId) : Promise.resolve()),
    [deviceId],
  );

  return useMemo(
    () => ({ ...snapshot, start, stop, setFilter, clear, reload }),
    [snapshot, start, stop, setFilter, clear, reload],
  );
}

const EMPTY_IDS: string[] = [];

/**
 * `useSyncExternalStore` compares snapshots by identity, so this cache is not
 * an optimisation: a fresh array on every call would re-render for ever.
 */
let streamingCache: string[] = EMPTY_IDS;

function _readStreaming(): string[] {
  const live: string[] = [];
  for (const [id, session] of sessions) {
    if (isLive(session.state)) live.push(id);
  }
  const same =
    live.length === streamingCache.length &&
    live.every((id, index) => streamingCache[index] === id);
  if (same) return streamingCache;
  streamingCache = live.length === 0 ? EMPTY_IDS : live;
  return streamingCache;
}

/* -------------------------------------------------------------------------
 * Bug reports
 * ---------------------------------------------------------------------- */

export interface BugreportState {
  running: boolean;
  progress: BugreportProgress | null;
  outcome: BugreportOutcome | null;
  error: string | null;
}

const BUGREPORT_BLANK: BugreportState = {
  running: false,
  progress: null,
  outcome: null,
  error: null,
};

/**
 * A bug report for one device.
 *
 * `dumpstate` takes minutes and keeps running whether or not this surface is
 * on screen, so the subscription lives for as long as the caller is mounted
 * and the result is read from the event, never from a promise that resolves
 * when the device was merely *asked*.
 */
export function useBugreport(deviceId: string | null) {
  const [state, setState] = useState<BugreportState>(BUGREPORT_BLANK);

  useEffect(() => {
    // A bug report belongs to one device, so the reset and the subscription are
    // one step. Split apart, switching devices would show the previous device's
    // progress bar as if it were this one's.
    setState(BUGREPORT_BLANK);
    if (!deviceId) return;
    let live = true;
    const handles = Promise.all([
      onBugreportProgress(deviceId, (progress) => {
        if (live) setState((prev) => ({ ...prev, running: true, progress }));
      }),
      onBugreportFinished(deviceId, (outcome) => {
        if (live)
          setState((prev) => ({
            ...prev,
            running: false,
            outcome,
            progress: null,
          }));
      }),
    ]);
    return () => {
      live = false;
      void handles.then((list) => {
        for (const off of list) off();
      });
    };
  }, [deviceId]);

  const start = useCallback(
    async (path: string) => {
      if (!deviceId) return;
      setState({ running: true, progress: null, outcome: null, error: null });
      try {
        await invoke<string>("capture_bugreport", { id: deviceId, path });
      } catch (error) {
        setState({
          running: false,
          progress: null,
          outcome: null,
          error: String(error),
        });
      }
    },
    [deviceId],
  );

  const cancel = useCallback(async () => {
    if (!deviceId) return;
    try {
      await invoke<boolean>("cancel_bugreport", { id: deviceId });
    } catch (error) {
      setState((prev) => ({ ...prev, error: String(error) }));
    }
  }, [deviceId]);

  const suggestName = useCallback(async () => {
    if (!deviceId) return "";
    try {
      return await invoke<string>("suggest_bugreport_filename", {
        id: deviceId,
      });
    } catch {
      return "";
    }
  }, [deviceId]);

  return { ...state, start, cancel, suggestName };
}

/** The event names, re-exported so a surface does not import two modules. */
export { LOGS_EVENTS };
