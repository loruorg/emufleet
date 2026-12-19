"use client";

/**
 * The app's own preferences.
 *
 * # Preferences
 *
 * Four values that no backend command owns: they are decisions this app makes
 * before it calls the backend, so they live here and are read by whichever
 * surface acts on them.
 *
 * - `bootPolicy` — what a newly created device gets. `set_boot_policy` is
 *   per-device, so this is the value the creation surface passes, and the
 *   settings pane can push it across the whole fleet in one action.
 * - `tileFps` — the rate `start_device_stream` asks for. The backend clamps and
 *   backs off on its own; this is only the opening bid.
 * - `captureDir` — passed as `options.directory` to `take_screenshot` and
 *   `start_recording`. `null` means "whatever `capture_settings()` says".
 * - `downloads` — how many installs run at once. The status bar's download
 *   ring sends it to the installer (`set_install_limit_cmd`); the rest wait in
 *   `queued`.
 * - `showEmulatorWindow` — every start passes `headless` as its inverse. Off
 *   by default: the device shows in this app, and a second window from the
 *   emulator is clutter.
 * - `checkForUpdates` — the update check at launch. On by default; off, the
 *   app asks GitHub only when the user checks in Settings > About.
 *
 * Every one of them is stored, validated on read and shared through an
 * external store, so two surfaces reading the same preference cannot disagree.
 */

import { useSyncExternalStore } from "react";

import { DEFAULT_TILE_FPS, MAX_FPS } from "@/types/stream";

/* -------------------------------------------------------------------------
 * Preferences
 * ---------------------------------------------------------------------- */

/** The boot policies a fleet-wide default can express. A named snapshot cannot. */
export type DefaultBootMode = "coldBoot" | "quickBoot";

export interface AppSettings {
  /** What a new device is created with, and what "apply to all" writes. */
  bootPolicy: DefaultBootMode;
  /** Opening frame rate for a device tile, in frames per second. */
  tileFps: number;
  /** Absolute directory for screenshots and recordings; null uses the backend default. */
  captureDir: string | null;
  /** How many system-image installs may run at once. */
  downloads: number;
  /** Open the emulator's own window beside this app at each start. */
  showEmulatorWindow: boolean;
  /** The device screen fills the window height, not a fixed share of it. */
  deviceFullHeight: boolean;
  /** Ask GitHub for a new version at launch. */
  checkForUpdates: boolean;
}

export const DEFAULT_SETTINGS: AppSettings = {
  bootPolicy: "quickBoot",
  tileFps: DEFAULT_TILE_FPS,
  captureDir: null,
  downloads: 2,
  showEmulatorWindow: false,
  deviceFullHeight: false,
  checkForUpdates: true,
};

/** The rates the tile control offers. Every one is inside the backend's bounds. */
export const TILE_RATES = [0.5, 1, 2, 4, 8] as const;
/** The ceiling the downloads control offers. */
export const MAX_DOWNLOADS = 4;

const STORAGE_KEY = "emufleet.settings";

/**
 * True for a path the backend will accept: absolute, and free of spaces.
 *
 * The emulator console splits its arguments on whitespace, so a capture or
 * capture-adjacent path containing one cannot be sent at all. Refusing it here
 * is how the field says so before a command fails.
 */
export function isUsablePath(value: string): boolean {
  const trimmed = value.trim();
  if (trimmed.length === 0) return false;
  if (/\s/.test(trimmed)) return false;
  return trimmed.startsWith("/") || /^[A-Za-z]:[\\/]/.test(trimmed);
}

function clamp(value: number, low: number, high: number): number {
  if (!Number.isFinite(value)) return low;
  return Math.min(high, Math.max(low, value));
}

/** Everything read back from storage is checked; a bad file cannot poison the UI. */
function sanitise(raw: unknown): AppSettings {
  if (typeof raw !== "object" || raw === null) return DEFAULT_SETTINGS;
  const value = raw as Partial<Record<keyof AppSettings, unknown>>;
  const captureDir =
    typeof value.captureDir === "string" && isUsablePath(value.captureDir)
      ? value.captureDir.trim()
      : null;
  return {
    bootPolicy: value.bootPolicy === "coldBoot" ? "coldBoot" : "quickBoot",
    tileFps:
      typeof value.tileFps === "number"
        ? clamp(value.tileFps, 0.5, MAX_FPS)
        : DEFAULT_SETTINGS.tileFps,
    captureDir,
    downloads:
      typeof value.downloads === "number"
        ? Math.round(clamp(value.downloads, 1, MAX_DOWNLOADS))
        : DEFAULT_SETTINGS.downloads,
    showEmulatorWindow: value.showEmulatorWindow === true,
    deviceFullHeight: value.deviceFullHeight === true,
    checkForUpdates: value.checkForUpdates !== false,
  };
}

let snapshot: AppSettings = DEFAULT_SETTINGS;
let hydrated = false;
const listeners = new Set<() => void>();

function hydrate(): void {
  if (hydrated || typeof window === "undefined") return;
  hydrated = true;
  try {
    const stored = window.localStorage.getItem(STORAGE_KEY);
    if (stored) snapshot = sanitise(JSON.parse(stored));
  } catch {
    // A private window, a cleared profile, a corrupt value: defaults are right.
  }
}

function readSnapshot(): AppSettings {
  hydrate();
  return snapshot;
}

function readServerSnapshot(): AppSettings {
  return DEFAULT_SETTINGS;
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Write a preference. Non-reactive callers can use this directly. */
export function setAppSetting<K extends keyof AppSettings>(
  key: K,
  value: AppSettings[K],
): void {
  const next = sanitise({ ...readSnapshot(), [key]: value });
  if (next[key] === snapshot[key]) return;
  snapshot = next;
  persist();
  for (const listener of listeners) listener();
}

/** Put every preference back to its default. */
export function resetAppSettings(): void {
  snapshot = DEFAULT_SETTINGS;
  persist();
  for (const listener of listeners) listener();
}

function persist(): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(snapshot));
  } catch {
    // Storage is a convenience here, never the source of truth for a command.
  }
}

/** Read the app's preferences from any surface. */
export function useAppSettings(): AppSettings {
  return useSyncExternalStore(subscribe, readSnapshot, readServerSnapshot);
}

/** The `directory` a screenshot or recording passes: the chosen folder, or the backend default. */
export function captureDirectory(): string | null {
  return readSnapshot().captureDir;
}

/** The `headless` flag every device start passes. */
export function startHeadless(): boolean {
  return !readSnapshot().showEmulatorWindow;
}
