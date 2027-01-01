"use client";

import { useSyncExternalStore } from "react";

/**
 * The first-run layer: whether it shows. It shows by itself while nothing is
 * set up; "Look around" hides it for this session, and any control that needs
 * setup brings it back.
 */

interface LayerState {
  opened: boolean;
  /** The user chose to look around while setup runs or before it starts. */
  hidden: boolean;
  /** The app that opens when setup is done. */
  appId: string | null;
}

const CLOSED: LayerState = {
  opened: false,
  hidden: false,
  appId: null,
};

let state: LayerState = CLOSED;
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

export function useLayerState(): LayerState {
  return useSyncExternalStore(
    subscribe,
    () => state,
    () => CLOSED,
  );
}

/** Show the layer. */
export function openSetup(): void {
  set({ ...state, opened: true, hidden: false });
}

export function readSetupApp(): string | null {
  return state.appId;
}

/** The app that opens when setup is done. */
export function setSetupApp(appId: string | null): void {
  if (state.appId !== appId) set({ ...state, appId });
}

/** Hide it; setup keeps running. */
export function hideSetup(): void {
  set({ ...state, opened: false, hidden: true });
}

/** Forget every choice, after a run that ended well. */
export function closeSetup(): void {
  set(CLOSED);
}
