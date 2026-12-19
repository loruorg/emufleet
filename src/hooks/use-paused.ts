"use client";

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useSyncExternalStore } from "react";
import { messageOf } from "@/hooks/use-fleet";
import i18n from "@/i18n";
import { showErrorToast } from "@/lib/toast-utils";
import type { Device } from "@/types/device";
import type { PausedEvent } from "@/types/vmstate";

/**
 * Which devices are paused (`src-tauri/src/vmstate`). The backend sends
 * `device-paused` on each pause and resume, so every window agrees. The first
 * read asks the backend, which also finds a device that was paused before the
 * app started.
 *
 * A pause shows only on a running device (`shownStatus`), so a device that
 * stopped while paused never reads as paused.
 */

let paused: ReadonlySet<string> = new Set();
const listeners = new Set<() => void>();
/** Pause or resume in flight, by device id. */
let pending: ReadonlySet<string> = new Set();
let started = false;

function publish(next: Partial<{ paused: Set<string>; pending: Set<string> }>) {
  if (next.paused) paused = next.paused;
  if (next.pending) pending = next.pending;
  for (const listener of listeners) listener();
}

function mark(id: string, on: boolean) {
  if (paused.has(id) === on) return;
  const next = new Set(paused);
  if (on) next.add(id);
  else next.delete(id);
  publish({ paused: next });
}

function start() {
  if (started || typeof window === "undefined") return;
  started = true;
  void listen<PausedEvent>("device-paused", (event) =>
    mark(event.payload.id, event.payload.paused),
  ).catch(() => {
    started = false;
  });
  void invoke<string[] | null>("paused_devices")
    .then((ids) => {
      if (Array.isArray(ids)) publish({ paused: new Set(ids) });
    })
    .catch(() => {
      /* No backend answer: nothing reads as paused. */
    });
}

function subscribe(listener: () => void) {
  start();
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Every paused device id. For a list; one device reads `usePaused`. */
export function usePausedIds(): ReadonlySet<string> {
  return useSyncExternalStore(
    subscribe,
    () => paused,
    () => paused,
  );
}

/** True while the device is paused. */
export function usePaused(id: string): boolean {
  return useSyncExternalStore(
    subscribe,
    () => paused.has(id),
    () => false,
  );
}

/** True while a pause or resume of the device runs. */
export function usePauseBusy(id: string): boolean {
  return useSyncExternalStore(
    subscribe,
    () => pending.has(id),
    () => false,
  );
}

/** True when the device is paused now. For code outside React. */
export function isPaused(id: string): boolean {
  return paused.has(id);
}

async function run(device: Device, pause: boolean): Promise<boolean> {
  if (pending.has(device.id)) return false;
  publish({ pending: new Set([...pending, device.id]) });
  try {
    await invoke(pause ? "pause_device" : "resume_device", { id: device.id });
    mark(device.id, pause);
    return true;
  } catch (failure) {
    showErrorToast(
      i18n.t(pause ? "vmstate.pauseFailed" : "vmstate.resumeFailed", {
        name: device.display_name,
      }),
      messageOf(failure),
    );
    return false;
  } finally {
    const next = new Set(pending);
    next.delete(device.id);
    publish({ pending: next });
  }
}

/** Freeze a running device. */
export function pauseDevice(device: Device): Promise<boolean> {
  return run(device, true);
}

/** Continue a paused device. */
export function resumeDevice(device: Device): Promise<boolean> {
  return run(device, false);
}
