"use client";

import { useSyncExternalStore } from "react";

import { EGGS } from "@/components/eggs/catalog";
import type { EggId } from "@/types/eggs";

/**
 * Which eggs this user has found, kept in browser storage. Nothing is sent
 * anywhere; clearing site data clears it.
 */

const STORAGE_KEY = "emufleet.eggs";
const EMPTY: readonly EggId[] = [];
const listeners = new Set<() => void>();
let found: readonly EggId[] = EMPTY;
let hydrated = false;

function isEgg(value: unknown): value is EggId {
  return typeof value === "string" && EGGS.includes(value as EggId);
}

function readStored(): readonly EggId[] {
  try {
    const parsed: unknown = JSON.parse(
      window.localStorage.getItem(STORAGE_KEY) ?? "[]",
    );
    if (!Array.isArray(parsed)) return EMPTY;
    // Keep the catalogue order, drop unknown or repeated ids.
    return EGGS.filter((id) =>
      parsed.some((value) => value === id && isEgg(value)),
    );
  } catch {
    return EMPTY;
  }
}

function read(): readonly EggId[] {
  if (!hydrated && typeof window !== "undefined") {
    found = readStored();
    hydrated = true;
  }
  return found;
}

function emit(): void {
  for (const listener of listeners) listener();
}

function onStorage(event: StorageEvent): void {
  if (event.key !== null && event.key !== STORAGE_KEY) return;
  found = readStored();
  emit();
}

function subscribe(listener: () => void): () => void {
  if (listeners.size === 0) window.addEventListener("storage", onStorage);
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0) window.removeEventListener("storage", onStorage);
  };
}

/** Record a find. Returns true the first time an egg is found. */
export function markFound(id: EggId): boolean {
  const current = read();
  if (current.includes(id)) return false;
  found = EGGS.filter((egg) => egg === id || current.includes(egg));
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(found));
  } catch {
    // The find still counts for this session when storage is unavailable.
  }
  emit();
  return true;
}

export function foundEggs(): readonly EggId[] {
  return read();
}

export function useFoundEggs(): readonly EggId[] {
  return useSyncExternalStore(subscribe, read, () => EMPTY);
}
