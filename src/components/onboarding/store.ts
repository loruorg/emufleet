"use client";

import { useSyncExternalStore } from "react";

/**
 * The first-run layer: whether it shows, and what it sets up. Apps come first.
 * It shows by itself while nothing is set up; "Look around" hides it for this
 * session, and any control that needs setup brings it back.
 */

/** What setup makes ready: apps on this computer, or the emulator tools. */
export type SetupSubject = "apps" | "emulator";

interface LayerState {
  subject: SetupSubject;
  opened: boolean;
  /** The user chose to look around while setup runs or before it starts. */
  hidden: boolean;
  /** Start at once when there is nothing to read first. */
  autostart: boolean;
  /** The app that opens when setup is done. */
  appId: string | null;
}

const CLOSED: LayerState = {
  subject: "apps",
  opened: false,
  hidden: false,
  autostart: false,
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

export interface SetupRequest {
  /** Apps, when it is not given. */
  for?: SetupSubject;
  /** Begin by itself when nothing downloads. */
  start?: boolean;
  /** An app of the library to open at the end. */
  appId?: string;
}

/** Show the layer. The user sees the size and presses, unless `start` applies. */
export function openSetup(request: SetupRequest = {}): void {
  set({
    subject: request.for ?? "apps",
    opened: true,
    hidden: false,
    autostart: request.start === true,
    appId: request.appId ?? (request.for === "emulator" ? null : state.appId),
  });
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
  set({ ...state, opened: false, hidden: true, autostart: false });
}

/** Forget every choice, after a run that ended well. */
export function closeSetup(): void {
  set(CLOSED);
}

/** The autostart was used. */
export function clearAutostart(): void {
  if (state.autostart) set({ ...state, autostart: false });
}
