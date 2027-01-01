"use client";

/**
 * The preferences that no backend command owns. They are stored, checked on
 * read and shared, so two screens that read one cannot disagree.
 */

import { useSyncExternalStore } from "react";

export interface AppSettings {
  /** Ask GitHub for a new version at launch. */
  checkForUpdates: boolean;
}

const DEFAULT_SETTINGS: AppSettings = { checkForUpdates: true };
const STORAGE_KEY = "emufleet.settings";

function sanitise(raw: unknown): AppSettings {
  if (typeof raw !== "object" || raw === null) return DEFAULT_SETTINGS;
  const value = raw as Partial<Record<keyof AppSettings, unknown>>;
  return { checkForUpdates: value.checkForUpdates !== false };
}

let snapshot: AppSettings = DEFAULT_SETTINGS;
let hydrated = false;
const listeners = new Set<() => void>();

function readSnapshot(): AppSettings {
  if (hydrated || typeof window === "undefined") return snapshot;
  hydrated = true;
  try {
    const stored = window.localStorage.getItem(STORAGE_KEY);
    if (stored) snapshot = sanitise(JSON.parse(stored));
  } catch {
    // A private window, a cleared profile, a corrupt value: defaults are right.
  }
  return snapshot;
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function setAppSetting<K extends keyof AppSettings>(
  key: K,
  value: AppSettings[K],
): void {
  snapshot = { ...readSnapshot(), [key]: value };
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(snapshot));
  } catch {
    // Without storage the choice holds until the app closes.
  }
  for (const listener of listeners) listener();
}

export function useAppSettings(): AppSettings {
  return useSyncExternalStore(subscribe, readSnapshot, () => DEFAULT_SETTINGS);
}
