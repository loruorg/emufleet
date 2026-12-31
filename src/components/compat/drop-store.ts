"use client";

import { useSyncExternalStore } from "react";

/** The app under a dragged folder. The drop host writes it, tiles read it. */
let target: string | null = null;
const listeners = new Set<() => void>();

export function setFolderTarget(id: string | null): void {
  if (id === target) return;
  target = id;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function useFolderTarget(): string | null {
  return useSyncExternalStore(
    subscribe,
    () => target,
    () => null,
  );
}
