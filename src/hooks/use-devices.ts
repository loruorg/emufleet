"use client";

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useSyncExternalStore } from "react";

import {
  applyStatus,
  idsKey,
  mergeDevices,
  sameEvent,
} from "@/hooks/fleet-model";
import { invokeList } from "@/lib/ipc";
import { API_REQUEST_EVENT, type ApiRequestRow } from "@/types/api";
import type { Device, DeviceStatusEvent } from "@/types/device";

/**
 * The fleet store: the device list and the last boot report of each device.
 *
 * The Rust watcher (`runtime::watcher`) sends a `device-status` event for each
 * active device on each tick. The store drops an event that repeats the last
 * one, and keeps each unchanged device object, so a component that selects
 * one device renders again only when that device changes. Nothing above the
 * selectors holds the list, so a status event does not render the shell.
 *
 * `refreshFleet` is for a reload that the user started (after create, delete,
 * start or stop). It asks the backend for one poll now. A write from the local
 * API reads the list only, once for a burst of requests.
 */

interface FleetState {
  devices: Device[];
  boot: Record<string, DeviceStatusEvent>;
  /** True until the first list read finishes. */
  loading: boolean;
  /** Set when the catalog could not be read. Safe to show as it is. */
  error: string | null;
  /** Set when the catalog was read but part of it was wrong. */
  warning: string | null;
}

let state: FleetState = {
  devices: [],
  boot: {},
  loading: true,
  error: null,
  warning: null,
};
const listeners = new Set<() => void>();

function set(patch: Partial<FleetState>) {
  const next = { ...state, ...patch };
  const changed = (Object.keys(patch) as (keyof FleetState)[]).some(
    (key) => next[key] !== state[key],
  );
  if (!changed) return;
  state = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function messageOf(failure: unknown): string {
  if (typeof failure === "string") return failure;
  if (failure instanceof Error) return failure.message;
  return String(failure);
}

function applyEvent(event: DeviceStatusEvent) {
  if (sameEvent(state.boot[event.id], event)) return;
  set({
    boot: { ...state.boot, [event.id]: event },
    devices: applyStatus(state.devices, event),
  });
}

/** Read the catalog. Cheap: no adb, no poll. */
export async function reloadDevices(): Promise<void> {
  try {
    const next = await invokeList<Device>("list_devices");
    set({
      devices: mergeDevices(state.devices, next),
      loading: false,
      error: null,
    });
  } catch (failure) {
    set({ loading: false, error: messageOf(failure) });
  }
}

async function readWarning() {
  try {
    set({ warning: await invoke<string | null>("device_store_warning") });
  } catch {
    // The catalog read decides if the fleet is readable; a warning that
    // cannot be read is not a second error.
    set({ warning: null });
  }
}

/** Reload after a user action: the list, one backend poll, the list again. */
export async function refreshFleet(): Promise<void> {
  // Paint what the catalog holds now, so the first frame is not empty while
  // the backend finishes its launch reconciliation.
  await reloadDevices();
  try {
    const events = await invokeList<DeviceStatusEvent>("refresh_device_status");
    for (const event of events) applyEvent(event);
  } catch (failure) {
    console.warn("refresh_device_status failed", failure);
  }
  // Reconciliation adopts emulators found alive and releases records whose
  // emulator died with the last session. No event says so, so read again.
  await reloadDevices();
}

/** Read the catalog and its warning again, after a read error. */
export async function retryFleet(): Promise<void> {
  await Promise.all([readWarning(), refreshFleet()]);
}

/** How long a burst of API writes waits before one list read. */
const API_SETTLE_MS = 250;

/**
 * Keep the store current. Mount one time, at the app root.
 */
export function useFleetSync() {
  useEffect(() => {
    let live = true;
    let settle = 0;
    void readWarning();
    void refreshFleet();
    const status = listen<DeviceStatusEvent>("device-status", (event) => {
      if (live) applyEvent(event.payload);
    });
    // A request can create, start, stop or delete a device, and the backend
    // sends no device event for it. A write reads the list once.
    const api = listen<ApiRequestRow>(API_REQUEST_EVENT, (event) => {
      const row = event.payload;
      if (!live || row.method === "GET" || row.status >= 400) return;
      window.clearTimeout(settle);
      settle = window.setTimeout(() => void reloadDevices(), API_SETTLE_MS);
    });
    return () => {
      live = false;
      window.clearTimeout(settle);
      void status.then((unlisten) => unlisten());
      void api.then((unlisten) => unlisten());
    };
  }, []);
}

function useFleetValue<T>(select: (current: FleetState) => T): T {
  const snapshot = useCallback(() => select(state), [select]);
  return useSyncExternalStore(subscribe, snapshot, snapshot);
}

const selectDevices = (current: FleetState) => current.devices;
const selectBoot = (current: FleetState) => current.boot;
const selectLoading = (current: FleetState) => current.loading;
const selectError = (current: FleetState) => current.error;
const selectWarning = (current: FleetState) => current.warning;
const selectIds = (current: FleetState) => idsKey(current.devices);

const NONE: Device[] = [];
const selectNone = () => NONE;

/**
 * Every device in the catalog, in backend order. With `active` false it
 * returns an empty list and does not render on changes (a closed palette).
 */
export function useDevices(active = true): Device[] {
  return useFleetValue(active ? selectDevices : selectNone);
}

/** One device, or `null`. Renders again only when that device changes. */
export function useDevice(id: string | null): Device | null {
  const select = useCallback(
    (current: FleetState) =>
      id ? (current.devices.find((device) => device.id === id) ?? null) : null,
    [id],
  );
  return useFleetValue(select);
}

/** The ids of the catalog in order, joined by newlines. */
export function useDeviceIdsKey(): string {
  return useFleetValue(selectIds);
}

/** The last boot report of each device. */
export function useBootReports(): Record<string, DeviceStatusEvent> {
  return useFleetValue(selectBoot);
}

/** The last boot report of one device, or `null` before one arrives. */
export function useBootReport(id: string | null): DeviceStatusEvent | null {
  const select = useCallback(
    (current: FleetState) => (id ? (current.boot[id] ?? null) : null),
    [id],
  );
  return useFleetValue(select);
}

/** True until the first catalog read finishes. */
export function useFleetLoading(): boolean {
  return useFleetValue(selectLoading);
}

/** The catalog read error and the catalog warning. */
export function useFleetHealth(): {
  error: string | null;
  warning: string | null;
} {
  const error = useFleetValue(selectError);
  const warning = useFleetValue(selectWarning);
  return { error, warning };
}

/** The current list, for code outside React (palette commands). */
export function readDevices(): Device[] {
  return state.devices;
}
