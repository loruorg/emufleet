"use client";

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useSyncExternalStore } from "react";

import {
  applyDeviceEvent,
  type PlayView,
  viewsOf,
} from "@/components/macros/model";
import { messageOf } from "@/hooks/use-fleet";
import { showErrorToast } from "@/lib/toast-utils";
import type {
  Macro,
  MacroDeviceEvent,
  MacroDraft,
  MacroRecording,
  MacroRun,
  MacroState,
  PlayOptions,
  PlayTarget,
} from "@/types/macros";

/**
 * The macro library, the recordings and what each device plays, kept in one
 * module store. Every window reads the state one time, then follows the
 * backend events, so the main window and a device window agree.
 */

interface Store {
  loaded: boolean;
  macros: Macro[];
  recordings: Record<string, MacroRecording>;
  plays: Record<string, PlayView>;
  /** Play options last used, for the next play. */
  options: PlayOptions;
}

let state: Store = {
  loaded: false,
  macros: [],
  recordings: {},
  plays: {},
  options: { speed: 1, repeat: { mode: "times", count: 1 }, gapMs: 0 },
};
const listeners = new Set<() => void>();

function set(patch: Partial<Store>) {
  state = { ...state, ...patch };
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

const read = () => state;

function byDevice(list: MacroRecording[]): Record<string, MacroRecording> {
  return Object.fromEntries(list.map((item) => [item.deviceId, item]));
}

let installed = false;

/** Read the state and follow the events. Safe to call from every surface. */
function install() {
  if (installed || typeof window === "undefined") return;
  installed = true;
  void invoke<MacroState | null>("macro_state")
    .then((next) => {
      if (!next) return set({ loaded: true });
      set({
        loaded: true,
        macros: next.macros ?? [],
        recordings: byDevice(next.recordings ?? []),
        plays: viewsOf(next.runs ?? []),
      });
    })
    .catch(() => set({ loaded: true }));
  void listen<Macro[]>("macro-library", (event) =>
    set({ macros: event.payload }),
  );
  void listen<MacroRecording[]>("macro-recording", (event) =>
    set({ recordings: byDevice(event.payload) }),
  );
  void listen<MacroDeviceEvent>("macro-device", (event) =>
    set({ plays: applyDeviceEvent(state.plays, event.payload) }),
  );
}

export function useMacros(): Store {
  useEffect(install, []);
  return useSyncExternalStore(subscribe, read, read);
}

export function useMacroList(): Macro[] {
  return useMacros().macros;
}

export function useRecording(deviceId: string): MacroRecording | null {
  return useMacros().recordings[deviceId] ?? null;
}

export function usePlay(deviceId: string): PlayView | null {
  return useMacros().plays[deviceId] ?? null;
}

/** Non-reactive read, for event handlers. */
export function readMacros(): Store {
  return state;
}

/** Run a command, toast its error, and give `null` when it failed. */
async function attempt<T>(
  title: string,
  run: () => Promise<T>,
): Promise<T | null> {
  try {
    return await run();
  } catch (error) {
    showErrorToast(title, messageOf(error));
    return null;
  }
}

export function startRecording(deviceId: string, title: string) {
  return attempt(title, async () => {
    const list = await invoke<MacroRecording[]>("start_macro_recording", {
      deviceId,
    });
    set({ recordings: byDevice(list ?? []) });
    return list;
  });
}

export function stopRecording(deviceId: string, name: string, title: string) {
  return attempt(title, async () => {
    try {
      const saved = await invoke<Macro>("stop_macro_recording", {
        deviceId,
        name,
      });
      return saved;
    } finally {
      const { [deviceId]: _, ...rest } = state.recordings;
      set({ recordings: rest });
    }
  });
}

export function cancelRecording(deviceId: string, title: string) {
  return attempt(title, async () => {
    await invoke("cancel_macro_recording", { deviceId });
    const { [deviceId]: _, ...rest } = state.recordings;
    set({ recordings: rest });
    return true;
  });
}

export function saveMacro(draft: MacroDraft, title: string) {
  return attempt(title, async () => {
    const saved = await invoke<Macro>("save_macro", { draft });
    const others = state.macros.filter((item) => item.id !== saved.id);
    set({
      macros: [...others, saved].sort((a, b) =>
        a.name.localeCompare(b.name, undefined, { sensitivity: "base" }),
      ),
    });
    return saved;
  });
}

export function deleteMacro(id: string, title: string) {
  return attempt(title, async () => {
    await invoke("delete_macro", { id });
    set({ macros: state.macros.filter((item) => item.id !== id) });
    return true;
  });
}

export function importMacro(path: string, title: string) {
  return attempt(title, () => invoke<Macro>("import_macro", { path }));
}

export function exportMacro(id: string, path: string, title: string) {
  return attempt(title, async () => {
    await invoke("export_macro", { id, path });
    return true;
  });
}

export function playMacro(
  macroId: string,
  target: PlayTarget,
  options: PlayOptions,
  title: string,
) {
  set({ options });
  return attempt(title, () =>
    invoke<MacroRun>("play_macro", { macroId, target, options }),
  );
}

/** Stop what plays on these devices, or everything with no ids. */
export function stopMacro(deviceIds: string[] | null, title: string) {
  return attempt(title, () =>
    invoke<number>("stop_macro", { runId: null, deviceIds }),
  );
}
