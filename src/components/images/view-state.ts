"use client";

import { useSyncExternalStore } from "react";

/**
 * Navigation into the library from outside it.
 *
 * A palette command or a device's image section runs on another tab, and
 * `push` always lands on the tab that is showing. So the caller files a
 * request here and switches to the library; the library's root pushes the
 * screen once its tab is the one in front.
 */

/** Every screen the library registers, by route id. */
export const LIBRARY = {
  version: "library.version",
  image: "library.image",
  search: "library.search",
  licences: "library.licences",
  licence: "library.licence",
} as const;

export type LibraryFilter = "all" | "installed" | "updates";

export interface LibraryRequest {
  screen: string;
  params: Record<string, string>;
  /** Identity of the request, so the same one is never pushed twice. */
  at: number;
}

let request: LibraryRequest | null = null;
let serial = 0;
const listeners = new Set<() => void>();

function emit() {
  for (const listener of listeners) listener();
}

/** Ask the library to push a screen as soon as its tab is in front. */
export function openInLibrary(
  screen: string,
  params: Record<string, string> = {},
): void {
  serial += 1;
  request = { screen, params, at: serial };
  emit();
}

/** Clear a request once it has been pushed. */
export function takeLibraryRequest(at: number): void {
  if (request?.at !== at) return;
  request = null;
  emit();
}

export function useLibraryRequest(): LibraryRequest | null {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => request,
    () => null,
  );
}
