"use client";

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useSyncExternalStore } from "react";
import { messageOf } from "@/hooks/use-fleet";
import i18n from "@/i18n";
import { showErrorToast } from "@/lib/toast-utils";
import type { DeviceLevel, EcoLevel, EcoSettings } from "@/types/eco";

/**
 * Eco mode, the live view limit of each device, and which devices are in the
 * background now (`src-tauri/src/eco`). The backend owns all three: the
 * settings are in its `eco.json`, and it sends `device-eco` when a device
 * goes to the background or comes back.
 */

interface EcoState {
  settings: EcoSettings;
  levels: Record<string, EcoLevel>;
}

let state: EcoState = {
  settings: { ecoMode: false, fpsLimits: {} },
  levels: {},
};
const listeners = new Set<() => void>();
let started = false;

function publish(patch: Partial<EcoState>) {
  state = { ...state, ...patch };
  for (const listener of listeners) listener();
}

function start() {
  if (started || typeof window === "undefined") return;
  started = true;
  void listen<DeviceLevel>("device-eco", (event) =>
    publish({
      levels: { ...state.levels, [event.payload.id]: event.payload.level },
    }),
  ).catch(() => {
    started = false;
  });
  void invoke<EcoSettings | null>("eco_settings")
    .then((settings) => {
      if (settings) publish({ settings });
    })
    .catch(() => {});
  void invoke<DeviceLevel[] | null>("eco_levels")
    .then((rows) => {
      if (!Array.isArray(rows)) return;
      publish({
        levels: Object.fromEntries(rows.map((row) => [row.id, row.level])),
      });
    })
    .catch(() => {});
}

function subscribe(listener: () => void) {
  start();
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useEcoSettings(): EcoSettings {
  return useSyncExternalStore(
    subscribe,
    () => state.settings,
    () => state.settings,
  );
}

/** True while the device runs at background priority. */
export function useInBackground(id: string): boolean {
  return useSyncExternalStore(
    subscribe,
    () => state.levels[id] === "background",
    () => false,
  );
}

async function write(
  command: string,
  args: Record<string, unknown>,
): Promise<void> {
  try {
    const settings = await invoke<EcoSettings>(command, args);
    if (settings) publish({ settings });
  } catch (failure) {
    showErrorToast(i18n.t("eco.saveFailed"), messageOf(failure));
  }
}

export function setEcoMode(on: boolean): Promise<void> {
  return write("set_eco_mode", { on });
}

/** `null` takes the limit off. */
export function setFpsLimit(id: string, fps: number | null): Promise<void> {
  return write("set_device_fps_limit", { id, fps });
}
