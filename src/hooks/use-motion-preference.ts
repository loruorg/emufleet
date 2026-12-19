"use client";

import { useSyncExternalStore } from "react";

import type { MotionPreference } from "@/types/motion-preference";

const STORAGE_KEY = "emufleet.motion";
const listeners = new Set<() => void>();
let preference: MotionPreference = "system";
let hydrated = false;
let media: MediaQueryList | undefined;

function readStored(): MotionPreference {
  try {
    return window.localStorage.getItem(STORAGE_KEY) === "reduced"
      ? "reduced"
      : "system";
  } catch {
    return "system";
  }
}

function readPreference(): MotionPreference {
  if (!hydrated && typeof window !== "undefined") {
    preference = readStored();
    hydrated = true;
  }
  return preference;
}

function onStorage(event: StorageEvent): void {
  if (event.key !== null && event.key !== STORAGE_KEY) return;
  const next = readStored();
  if (next === preference) return;
  preference = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  if (listeners.size === 0) window.addEventListener("storage", onStorage);
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0) window.removeEventListener("storage", onStorage);
  };
}

export function setMotionPreference(next: MotionPreference): void {
  if (readPreference() === next) return;
  preference = next;
  try {
    window.localStorage.setItem(STORAGE_KEY, next);
  } catch {
    // The choice still takes effect when browser storage is unavailable.
  }
  for (const listener of listeners) listener();
}

export function useMotionPreference(): MotionPreference {
  return useSyncExternalStore(subscribe, readPreference, () => "system");
}

function systemQuery(): MediaQueryList | undefined {
  if (typeof window === "undefined") return undefined;
  media ??= window.matchMedia("(prefers-reduced-motion: reduce)");
  return media;
}

function subscribeSystem(listener: () => void): () => void {
  const query = systemQuery();
  query?.addEventListener("change", listener);
  return () => query?.removeEventListener("change", listener);
}

function readSystem(): boolean {
  return systemQuery()?.matches ?? false;
}

/** Also reacts when the OS preference changes while the app is open. */
export function useMotionReduced(): boolean {
  const choice = useMotionPreference();
  const system = useSyncExternalStore(subscribeSystem, readSystem, () => false);
  return choice === "reduced" || system;
}
