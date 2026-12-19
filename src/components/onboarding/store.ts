"use client";

import { useSyncExternalStore } from "react";

/**
 * Whether the first-run layer shows. It shows by itself while the Android
 * tools are missing; "Look around" hides it for this session, and the setup
 * card or any "Set up" control brings it back.
 */

interface LayerState {
  /** The user asked for it: a "Set up" control, or the setup card. */
  opened: boolean;
  /** The user chose to look around while setup runs or before it starts. */
  hidden: boolean;
  /** Start at once when there is nothing to download (no licence to show). */
  autostart: boolean;
}

let state: LayerState = { opened: false, hidden: false, autostart: false };
const listeners = new Set<() => void>();

function set(next: LayerState) {
  state = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

const SERVER: LayerState = { opened: false, hidden: false, autostart: false };

export function useLayerState(): LayerState {
  return useSyncExternalStore(
    subscribe,
    () => state,
    () => SERVER,
  );
}

/**
 * Show the first-run layer. With `start`, setup begins by itself when it has
 * nothing to download; otherwise the user still sees the sizes and presses.
 */
export function openSetup(options: { start?: boolean } = {}): void {
  set({ opened: true, hidden: false, autostart: options.start === true });
}

/** Hide it; setup keeps running. */
export function hideSetup(): void {
  set({ opened: false, hidden: true, autostart: false });
}

/** Forget every choice, after a run that ended in a device. */
export function closeSetup(): void {
  set({ opened: false, hidden: false, autostart: false });
}

/** The autostart was used. */
export function clearAutostart(): void {
  if (state.autostart) set({ ...state, autostart: false });
}
