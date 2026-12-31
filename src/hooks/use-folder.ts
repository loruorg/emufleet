"use client";

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useSyncExternalStore } from "react";

import { DEVICE_FOLDER_EVENT, type DeviceFolder } from "@/types/folder";

/**
 * The folder of each emulator, as the backend last said it. Every window has
 * the same, because the backend sends each change to all of them.
 */

let folders: ReadonlyMap<string, DeviceFolder> = new Map();
const listeners = new Set<() => void>();
let started = false;

function keep(folder: DeviceFolder | null) {
  if (!folder?.deviceId) return;
  folders = new Map(folders).set(folder.deviceId, folder);
  for (const listener of listeners) listener();
}

function start() {
  if (started || typeof window === "undefined") return;
  started = true;
  void listen<DeviceFolder>(DEVICE_FOLDER_EVENT, (event) =>
    keep(event.payload),
  ).catch(() => {
    started = false;
  });
}

function subscribe(listener: () => void) {
  start();
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** The folder of an emulator, or null until the backend has answered. */
export function useDeviceFolder(id: string): DeviceFolder | null {
  useEffect(() => {
    void invoke<DeviceFolder | null>("device_folder", { id })
      .then(keep)
      .catch(() => {
        /* No backend answer: the row stays away. */
      });
  }, [id]);
  return useSyncExternalStore(
    subscribe,
    () => folders.get(id) ?? null,
    () => null,
  );
}

/** Give an emulator a folder, or take it away with null. */
export async function setDeviceFolder(
  id: string,
  path: string | null,
): Promise<void> {
  keep(await invoke<DeviceFolder>("set_device_folder", { id, path }));
}

/**
 * Yes to what the folder asked. With `remove`, a folder that is empty on
 * purpose deletes its files in Android too.
 */
export async function confirmDeviceFolder(
  id: string,
  remove = false,
): Promise<void> {
  keep(
    await invoke<DeviceFolder>("confirm_device_folder", { id, delete: remove }),
  );
}
