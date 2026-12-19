"use client";

import { useSyncExternalStore } from "react";

import type { RouteParams } from "@/components/shell/shell-context";

/**
 * Screens pushed onto the Connect tab from outside it.
 *
 * A palette command runs with no access to the stack, and `push` lands on the
 * tab in front. So the command files a request here and switches to Connect;
 * the Connect screen pushes the screen once its tab is in front.
 */

export interface ScreenRequest {
  screen: string;
  params?: RouteParams;
  /** Identity of the request, so it is pushed once. */
  at: number;
}

let request: ScreenRequest | null = null;
let serial = 0;
const listeners = new Set<() => void>();

function emit() {
  for (const listener of listeners) listener();
}

/** Ask the Connect tab to push `screen`. */
export function requestConnectScreen(screen: string, params?: RouteParams) {
  serial += 1;
  request = { screen, params, at: serial };
  emit();
}

export function takeConnectRequest(at: number): void {
  if (request?.at !== at) return;
  request = null;
  emit();
}

export function useConnectRequest(): ScreenRequest | null {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => request,
    () => null,
  );
}
