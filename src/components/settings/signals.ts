"use client";

/**
 * Two tiny stores that let a command in the palette and a section header talk
 * to a surface they do not own.
 *
 * Neither is state: they are events and cached readouts, kept out of React so
 * a header that must render a summary does not have to mount the body that
 * loaded it.
 */

import { useCallback, useSyncExternalStore } from "react";

/* -------------------------------------------------------------------------
 * "Show me the host report"
 * ---------------------------------------------------------------------- */

/**
 * A request to open the full host report on the settings tab.
 *
 * It is held until the settings root consumes it rather than fired as an
 * event, because the palette asks while switching tabs: on a first visit the
 * settings root does not exist yet, and on a later one the shell has not yet
 * made settings the active tab, so a push made on the spot would land on the
 * wrong stack.
 */
let hostRequested = false;
const hostListeners = new Set<() => void>();

/** Ask the settings tab to show the full host report. */
export function focusHostReport(): void {
  hostRequested = true;
  for (const listener of hostListeners) listener();
}

/** Take the pending request, if any. True at most once per request. */
export function takeHostReportRequest(): boolean {
  const pending = hostRequested;
  hostRequested = false;
  return pending;
}

/** Whether a request is waiting. Re-renders when one arrives. */
export function useHostReportRequest(): boolean {
  return useSyncExternalStore(
    (listener) => {
      hostListeners.add(listener);
      return () => {
        hostListeners.delete(listener);
      };
    },
    () => hostRequested,
    () => false,
  );
}

/* -------------------------------------------------------------------------
 * Section summaries
 * ---------------------------------------------------------------------- */

/**
 * A keyed cache an inspector section's BODY fills and its HEADER reads.
 *
 * The header row renders whether the section is open or closed, so a summary
 * that fetched its own data would fire a device round trip for every section
 * on every selection — thirty devices arrowed through would be a hundred and
 * twenty adb calls. Instead the body publishes what it already loaded, and the
 * header shows it only once it exists.
 */
export interface KeyedStore<T> {
  set: (key: string, value: T) => void;
  clear: (key: string) => void;
  read: (key: string) => T | null;
  useValue: (key: string | null) => T | null;
}

export function createKeyedStore<T>(): KeyedStore<T> {
  const values = new Map<string, T>();
  const listeners = new Set<() => void>();

  const emit = () => {
    for (const listener of listeners) listener();
  };

  const subscribe = (listener: () => void) => {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  };

  const read = (key: string): T | null => values.get(key) ?? null;

  const set = (key: string, value: T) => {
    values.set(key, value);
    emit();
  };

  const clear = (key: string) => {
    if (values.delete(key)) emit();
  };

  // The snapshot is the stored value's own identity, so this only re-renders
  // when a body actually publishes something new.
  // biome-ignore lint/correctness/noComponentHookFactories: built once per module-level signal, so the hook identity is stable.
  const useValue = (key: string | null) => {
    const snapshot = useCallback(() => (key ? read(key) : null), [key]);
    return useSyncExternalStore(subscribe, snapshot, nothing);
  };

  return { set, clear, read, useValue };
}

function nothing(): null {
  return null;
}
