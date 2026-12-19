"use client";

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useSyncExternalStore } from "react";

import { messageOf } from "@/hooks/use-fleet";
import {
  CORE_PROTOCOLS,
  type CoreProgress,
  type CoreStatus,
  type DeviceRoute,
  EGRESS_CHANGED_EVENT,
  EGRESS_CORE_PROGRESS_EVENT,
  EGRESS_DEVICE_EVENT,
  type EgressLibrary,
  type ImportPreview,
  type ImportResult,
  type ProxyEntry,
  type ProxyInput,
  type ProxyProtocol,
  type RouteCheck,
  type RouteEntry,
  type VpnEntry,
} from "@/types/egress";

/**
 * The routes library, shared by every screen that shows it.
 *
 * Each screen of a stack is its own layer, and the same proxy shows on the
 * Connect tab, on its detail screen and in a device's route picker at once.
 * One module-scope store keeps them in step: one read of the library, one
 * set of event listeners, and one record of which checks are running.
 */

export interface EgressState {
  library: EgressLibrary | null;
  /** The library read failed. Over a good library, the library is kept. */
  error: string | null;
  /** Route ids with a check running now. */
  checking: ReadonlySet<string>;
  /** Route ids that wait their turn in a "Check all" run. */
  queued: ReadonlySet<string>;
  /** The current "Check all" run. */
  run: { total: number; done: number; ids: ReadonlySet<string> } | null;
  /** A check that could not run at all, by route id. */
  checkErrors: Readonly<Record<string, string>>;
  /** The latest known route of each device, by device id. */
  devices: Readonly<Record<string, DeviceRoute>>;
  core: CoreStatus | null;
  coreProgress: CoreProgress | null;
  coreInstalling: boolean;
  coreError: string | null;
}

const EMPTY_SET: ReadonlySet<string> = new Set();

let state: EgressState = {
  library: null,
  error: null,
  checking: EMPTY_SET,
  queued: EMPTY_SET,
  run: null,
  checkErrors: {},
  devices: {},
  core: null,
  coreProgress: null,
  coreInstalling: false,
  coreError: null,
};

const listeners = new Set<() => void>();

function set(patch: Partial<EgressState>) {
  state = { ...state, ...patch };
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  start();
  return () => {
    listeners.delete(listener);
  };
}

const read = () => state;

/** The whole store. Re-renders on every change. */
export function useEgress(): EgressState {
  return useSyncExternalStore(subscribe, read, read);
}

/* -------------------------------------------------------------------------
 * Reads
 * ---------------------------------------------------------------------- */

let started = false;
let libraryRun: Promise<void> | null = null;
let libraryAgain = false;

/** Listen once for the app's lifetime, and read the library once. */
function start() {
  if (started || typeof window === "undefined") return;
  started = true;
  void reloadLibrary();
  void reloadCore();
  const subscriptions = [
    listen(EGRESS_CHANGED_EVENT, () => {
      void reloadLibrary();
      void reloadKnownDevices();
      void reloadCore();
    }),
    listen<DeviceRoute>(EGRESS_DEVICE_EVENT, (event) => {
      putDevice(event.payload);
    }),
    listen<CoreProgress>(EGRESS_CORE_PROGRESS_EVENT, (event) => {
      set({ coreProgress: event.payload });
    }),
  ];
  // No Tauri behind the page: the reads above say so in their own error.
  for (const subscription of subscriptions) {
    void subscription.catch(() => {});
  }
}

/** Read the library again. A read asked for mid-read runs once more after. */
export function reloadLibrary(): Promise<void> {
  if (libraryRun) {
    libraryAgain = true;
    return libraryRun;
  }
  const run = (async () => {
    try {
      const library = await invoke<EgressLibrary | null>("egress_library");
      set({
        library: {
          proxies: Array.isArray(library?.proxies) ? library.proxies : [],
          vpns: Array.isArray(library?.vpns) ? library.vpns : [],
          assignments: Array.isArray(library?.assignments)
            ? library.assignments
            : [],
        },
        error: null,
      });
    } catch (failure) {
      set({ error: messageOf(failure) });
    } finally {
      libraryRun = null;
      if (libraryAgain) {
        libraryAgain = false;
        void reloadLibrary();
      }
    }
  })();
  libraryRun = run;
  return run;
}

async function reloadCore() {
  try {
    const core = await invoke<CoreStatus>("egress_core_status");
    set({ core });
  } catch {
    // The card that needs the core says so when the install itself fails.
  }
}

function putDevice(route: DeviceRoute) {
  set({ devices: { ...state.devices, [route.deviceId]: route } });
}

/** Read one device's route. */
async function reloadDevice(deviceId: string): Promise<void> {
  try {
    const route = await invoke<DeviceRoute>("egress_device_route", {
      deviceId,
    });
    putDevice(route);
  } catch {
    // A device the backend does not know yet has no route to show.
  }
}

function reloadKnownDevices() {
  return Promise.all(Object.keys(state.devices).map(reloadDevice));
}

/**
 * Keep one device's route current while a card for it is on screen.
 *
 * State changes arrive as events. The byte counters move without one, so a
 * visible card for an active route asks again every few seconds; a hidden
 * window asks nothing.
 */
export function useDeviceRoute(deviceId: string | null): DeviceRoute | null {
  return useDeviceRoutes(deviceId ? [deviceId] : [])[0] ?? null;
}

/** {@link useDeviceRoute} for several devices: the users of one route. */
export function useDeviceRoutes(deviceIds: readonly string[]): DeviceRoute[] {
  const egress = useEgress();
  const key = deviceIds.join("\n");
  const routes = deviceIds
    .map((id) => egress.devices[id])
    .filter((route): route is DeviceRoute => route !== undefined);
  const live = routes
    .filter((route) => route.state === "active")
    .map((route) => route.deviceId)
    .join("\n");
  useEffect(() => {
    for (const id of key.split("\n").filter(Boolean)) void reloadDevice(id);
  }, [key]);
  useEffect(() => {
    const ids = live.split("\n").filter(Boolean);
    if (ids.length === 0) return;
    const timer = window.setInterval(() => {
      if (document.visibilityState !== "visible") return;
      for (const id of ids) void reloadDevice(id);
    }, POLL_MS);
    return () => window.clearInterval(timer);
  }, [live]);
  return routes;
}

/** How often a visible card for an active route reads its byte counts. */
export const POLL_MS = 2000;

/* -------------------------------------------------------------------------
 * Derived reads
 * ---------------------------------------------------------------------- */

export function findRoute(
  library: EgressLibrary | null,
  id: string | null | undefined,
): RouteEntry | null {
  if (!library || !id) return null;
  return (
    library.proxies.find((entry) => entry.id === id) ??
    library.vpns.find((entry) => entry.id === id) ??
    null
  );
}

/** Ids of the devices assigned to a route. */
export function devicesOn(
  library: EgressLibrary | null,
  routeId: string,
): string[] {
  if (!library) return [];
  return library.assignments
    .filter((assignment) => assignment.routeId === routeId)
    .map((assignment) => assignment.deviceId);
}

export function needsCore(protocol: ProxyProtocol): boolean {
  return CORE_PROTOCOLS.includes(protocol);
}

/** The "Check all" run, when it checks any of these routes. */
export function runOver(
  snapshot: EgressState,
  routes: readonly RouteEntry[],
): EgressState["run"] {
  const run = snapshot.run;
  return run && routes.some((route) => run.ids.has(route.id)) ? run : null;
}

/** True when a saved proxy needs the core and the core is not there. */
export function coreMissing(snapshot: EgressState): boolean {
  if (snapshot.core?.installed) return false;
  if (snapshot.core?.needed) return true;
  return (
    snapshot.library?.proxies.some((proxy) => needsCore(proxy.protocol)) ??
    false
  );
}

/* -------------------------------------------------------------------------
 * Checks
 * ---------------------------------------------------------------------- */

/** Store a fresh check on its route, so every screen shows it at once. */
function putCheck(id: string, check: RouteCheck) {
  const library = state.library;
  if (!library) return;
  const patch = <T extends RouteEntry>(entry: T): T =>
    entry.id === id ? { ...entry, lastCheck: check } : entry;
  set({
    library: {
      ...library,
      proxies: library.proxies.map(patch<ProxyEntry>),
      vpns: library.vpns.map(patch<VpnEntry>),
    },
  });
}

function without(source: ReadonlySet<string>, id: string): Set<string> {
  const next = new Set(source);
  next.delete(id);
  return next;
}

const historyListeners = new Set<(id: string) => void>();

/** Called after every finished check, so a history card can read again. */
export function onChecked(listener: (id: string) => void): () => void {
  historyListeners.add(listener);
  return () => {
    historyListeners.delete(listener);
  };
}

/** Check one route now. Resolves with the result, or null if it could not run. */
export async function checkRoute(id: string): Promise<RouteCheck | null> {
  if (state.checking.has(id)) return null;
  const errors = { ...state.checkErrors };
  delete errors[id];
  set({
    checking: new Set(state.checking).add(id),
    queued: without(state.queued, id),
    checkErrors: errors,
  });
  try {
    const check = await invoke<RouteCheck>("egress_check", { id });
    putCheck(id, check);
    return check;
  } catch (failure) {
    set({ checkErrors: { ...state.checkErrors, [id]: messageOf(failure) } });
    return null;
  } finally {
    set({ checking: without(state.checking, id) });
    for (const listener of historyListeners) listener(id);
  }
}

/** How many checks a "Check all" run keeps in flight. */
const CHECK_LANES = 3;
/** Bumped by every "Check all" start and stop. */
let runSerial = 0;

/**
 * Check every given route, a few at a time. Each row shows its own state:
 * queued, running, then its result.
 */
export async function checkAll(ids: string[]): Promise<void> {
  if (state.run || ids.length === 0) return;
  // A stopped run's lanes may still be awaiting a check when the next run
  // starts; the serial keeps them from touching it.
  runSerial += 1;
  const serial = runSerial;
  const current = () => serial === runSerial && state.run !== null;
  const queue = [...ids];
  set({
    queued: new Set(ids),
    run: { total: ids.length, done: 0, ids: new Set(ids) },
  });
  const lane = async () => {
    for (let id = queue.shift(); id !== undefined; id = queue.shift()) {
      if (!current()) return;
      if (!state.queued.has(id)) continue;
      await checkRoute(id);
      const run = state.run;
      if (run && current()) set({ run: { ...run, done: run.done + 1 } });
    }
  };
  await Promise.all(Array.from({ length: CHECK_LANES }, lane));
  if (serial === runSerial) set({ run: null, queued: EMPTY_SET });
}

/** Stop a "Check all" run. Checks in flight finish; the queue is dropped. */
export function stopCheckAll() {
  runSerial += 1;
  set({ run: null, queued: EMPTY_SET });
}

/* -------------------------------------------------------------------------
 * Writes
 * ---------------------------------------------------------------------- */

export async function saveProxy(input: ProxyInput): Promise<ProxyEntry> {
  const saved = await invoke<ProxyEntry>("egress_save_proxy", { input });
  await reloadLibrary();
  return saved;
}

export async function updateRoute(
  id: string,
  patch: { name?: string; tags?: string[] },
): Promise<RouteEntry> {
  const saved = await invoke<RouteEntry>("egress_update", { id, ...patch });
  await reloadLibrary();
  return saved;
}

export async function deleteRoute(id: string): Promise<void> {
  await invoke("egress_delete", { id });
  await reloadLibrary();
}

export async function assignRoute(
  deviceId: string,
  routeId: string | null,
): Promise<DeviceRoute> {
  const route = await invoke<DeviceRoute>("egress_assign", {
    deviceId,
    routeId,
  });
  putDevice(route);
  await reloadLibrary();
  return route;
}

export function importPreview(
  text: string,
  defaultProtocol: ProxyProtocol | undefined,
): Promise<ImportPreview> {
  return invoke<ImportPreview>("egress_import_preview", {
    text,
    defaultProtocol,
  });
}

export async function importCommit(
  text: string,
  lines: number[],
  defaultProtocol: ProxyProtocol | undefined,
): Promise<ImportResult> {
  const result = await invoke<ImportResult>("egress_import_commit", {
    text,
    lines,
    defaultProtocol,
  });
  await reloadLibrary();
  return result;
}

export function exportRoutes(
  ids: string[] | null,
  format: "txt" | "json",
): Promise<string> {
  return invoke<string>("egress_export", { ids, format });
}

/** The text of a file dropped on the window. */
export function readImportFile(path: string): Promise<string> {
  return invoke<string>("egress_read_import_file", { path });
}

/** Write the export to a file the user chose; owner-only on disk. */
export function exportRoutesToFile(
  path: string,
  ids: string[] | null,
  format: "txt" | "json",
): Promise<void> {
  return invoke<void>("egress_export_file", { path, ids, format });
}

export async function checkHistory(id: string): Promise<RouteCheck[]> {
  const rows = await invoke<RouteCheck[] | null>("egress_check_history", {
    id,
  });
  return Array.isArray(rows) ? rows : [];
}

/** Download and install the core. Progress arrives on its own event. */
export async function installCore(): Promise<CoreStatus | null> {
  if (state.coreInstalling) return null;
  set({ coreInstalling: true, coreError: null, coreProgress: null });
  try {
    const core = await invoke<CoreStatus>("egress_core_install");
    set({ core });
    return core;
  } catch (failure) {
    set({ coreError: messageOf(failure) });
    return null;
  } finally {
    set({ coreInstalling: false, coreProgress: null });
  }
}
