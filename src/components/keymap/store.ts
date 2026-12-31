"use client";

import { invoke } from "@tauri-apps/api/core";
import { useEffect, useSyncExternalStore } from "react";

import type { KeymapProfile, KeymapSettings, Keymaps } from "@/types/keymap";

/**
 * Game controls state for this window: the saved profiles, and for each
 * device whether controls are on and whether the editor is open.
 *
 * Each window keeps its own copy. The profiles are read again when the
 * editor opens and the active profile comes from the backend each time the
 * foreground app is checked, so an edit in another window shows here soon.
 */

interface State {
  keymaps: Keymaps;
  /** Devices with game controls on. */
  on: ReadonlySet<string>;
  /** The device whose editor is open, if one is. */
  editing: string | null;
}

let state: State = {
  keymaps: { profiles: [], settings: { hints: "show" } },
  on: new Set(),
  editing: null,
};
let loaded: Promise<void> | null = null;
const listeners = new Set<() => void>();

function publish(next: Partial<State>) {
  state = { ...state, ...next };
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function reloadKeymaps(): Promise<void> {
  loaded = invoke<Keymaps | null>("list_keymaps").then(
    (keymaps) => {
      if (keymaps) publish({ keymaps });
    },
    () => {
      loaded = null;
    },
  );
  return loaded;
}

function useLoaded() {
  useEffect(() => {
    if (!loaded) void reloadKeymaps();
  }, []);
}

export function useKeymaps(): Keymaps {
  useLoaded();
  return useSyncExternalStore(
    subscribe,
    () => state.keymaps,
    () => state.keymaps,
  );
}

export function useControlsOn(deviceId: string): boolean {
  return useSyncExternalStore(
    subscribe,
    () => state.on.has(deviceId),
    () => false,
  );
}

export function useEditing(deviceId: string): boolean {
  return useSyncExternalStore(
    subscribe,
    () => state.editing === deviceId,
    () => false,
  );
}

/**
 * True once game controls are in use on a device: on now, or a profile that
 * can apply to it.
 */
export function useGameControls(deviceId: string): boolean {
  const on = useControlsOn(deviceId);
  const { profiles } = useKeymaps();
  return (
    on ||
    profiles.some(
      (profile) => profile.deviceId === null || profile.deviceId === deviceId,
    )
  );
}

export function controlsOn(deviceId: string): boolean {
  return state.on.has(deviceId);
}

export function setControlsOn(deviceId: string, on: boolean) {
  const next = new Set(state.on);
  if (on) next.add(deviceId);
  else next.delete(deviceId);
  publish({ on: next });
}

export function toggleControls(deviceId: string) {
  setControlsOn(deviceId, !state.on.has(deviceId));
}

export function openEditor(deviceId: string | null) {
  if (deviceId) void reloadKeymaps();
  publish({ editing: deviceId });
}

export async function saveProfile(
  profile: KeymapProfile,
): Promise<KeymapProfile> {
  const saved = await invoke<KeymapProfile>("save_keymap", { profile });
  const profiles = state.keymaps.profiles.some((p) => p.id === saved.id)
    ? state.keymaps.profiles.map((p) => (p.id === saved.id ? saved : p))
    : [...state.keymaps.profiles, saved];
  publish({ keymaps: { ...state.keymaps, profiles } });
  return saved;
}

export async function deleteProfile(id: string): Promise<void> {
  await invoke("delete_keymap", { id });
  publish({
    keymaps: {
      ...state.keymaps,
      profiles: state.keymaps.profiles.filter((p) => p.id !== id),
    },
  });
}

export async function setKeymapSettings(
  settings: KeymapSettings,
): Promise<void> {
  const saved = await invoke<KeymapSettings>("set_keymap_settings", {
    settings,
  });
  publish({ keymaps: { ...state.keymaps, settings: saved } });
}

export async function importProfile(
  path: string,
  deviceId: string,
): Promise<KeymapProfile> {
  const saved = await invoke<KeymapProfile>("import_keymap", {
    path,
    deviceId,
  });
  publish({
    keymaps: {
      ...state.keymaps,
      profiles: [...state.keymaps.profiles, saved],
    },
  });
  return saved;
}

export function exportProfile(id: string, path: string): Promise<void> {
  return invoke("export_keymap", { id, path });
}
