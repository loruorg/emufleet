"use client";

import { useCallback, useEffect, useSyncExternalStore } from "react";

/**
 * A tiny per-device resource cache.
 *
 * Two things in this surface read the same backend call: a section's `summary`
 * (rendered whenever the device is selected, open or closed) and its body
 * (rendered only while open). Both `read_device_hardware` and `disk_info` spawn
 * host processes — a `ps`/`lsof` lock probe and a `qemu-img info` per image —
 * so firing one per consumer, per render, per arrow-key step through a
 * thirty-device fleet is not acceptable.
 *
 * So: one entry per device id, shared by every consumer, an in-flight promise
 * that late subscribers join rather than duplicate, and a short debounce so
 * holding the arrow key down does not spawn thirty `qemu-img` processes. A
 * cached entry is served immediately and never silently refetched; the surface
 * reloads it explicitly after anything that changes the answer.
 */

export interface ResourceEntry<T> {
  data: T | null;
  loading: boolean;
  /** Always a human-readable sentence. Never an Error object. */
  error: string | null;
}

export interface ResourceView<T> extends ResourceEntry<T> {
  reload: () => Promise<void>;
}

const IDLE: ResourceEntry<never> = { data: null, loading: false, error: null };

export interface Resource<T> {
  /**
   * `revision` names the state the answer depends on, such as the device's
   * status. A cached answer read under another revision is read again: a
   * lock read while the device ran is stale once it stops.
   */
  useEntry: (
    key: string | null,
    debounceMs?: number,
    revision?: string,
  ) => ResourceView<T>;
  /** Replace the cached value, e.g. with what a mutation returned. */
  set: (key: string, value: T) => void;
  /** Drop the cached value so the next read fetches again. */
  invalidate: (key: string) => void;
  reload: (key: string) => Promise<void>;
  peek: (key: string) => T | null;
}

export function createResource<T>(
  load: (key: string) => Promise<T>,
): Resource<T> {
  const entries = new Map<string, ResourceEntry<T>>();
  const inFlight = new Map<string, Promise<void>>();
  /** The revision each cached answer was last asked for under. */
  const revisions = new Map<string, string>();
  const listeners = new Set<() => void>();

  const emit = () => {
    for (const listener of listeners) listener();
  };

  const put = (key: string, entry: ResourceEntry<T>) => {
    entries.set(key, entry);
    emit();
  };

  const fetchNow = (key: string): Promise<void> => {
    const running = inFlight.get(key);
    if (running) return running;

    const previous = entries.get(key);
    put(key, {
      data: previous?.data ?? null,
      loading: true,
      error: null,
    });

    const promise = load(key)
      .then((data) => {
        put(key, { data, loading: false, error: null });
      })
      .catch((error: unknown) => {
        put(key, {
          data: null,
          loading: false,
          error: messageOf(error),
        });
      })
      .finally(() => {
        inFlight.delete(key);
      });

    inFlight.set(key, promise);
    return promise;
  };

  const subscribe = (listener: () => void) => {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  };

  const snapshotFor = (key: string | null): ResourceEntry<T> =>
    (key ? entries.get(key) : undefined) ?? IDLE;

  // biome-ignore lint/correctness/noComponentHookFactories: built once per module-level resource, so the hook identity is stable.
  const useEntry = (
    key: string | null,
    debounceMs = 180,
    revision?: string,
  ): ResourceView<T> => {
    const read = useCallback(() => snapshotFor(key), [key]);
    const entry = useSyncExternalStore(subscribe, read, read);

    useEffect(() => {
      if (!key) return;
      if (entries.has(key)) {
        const previous = revisions.get(key);
        if (revision !== undefined) revisions.set(key, revision);
        if (
          revision !== undefined &&
          previous !== undefined &&
          previous !== revision
        ) {
          void fetchNow(key);
        }
        return;
      }
      if (revision !== undefined) revisions.set(key, revision);
      const timer = window.setTimeout(() => {
        if (!entries.has(key)) void fetchNow(key);
      }, debounceMs);
      return () => window.clearTimeout(timer);
    }, [key, debounceMs, revision]);

    const reload = useCallback(
      () => (key ? fetchNow(key) : Promise.resolve()),
      [key],
    );

    return { ...entry, reload };
  };

  return {
    useEntry,
    set: (key, value) => put(key, { data: value, loading: false, error: null }),
    invalidate: (key) => {
      entries.delete(key);
      emit();
    },
    reload: fetchNow,
    peek: (key) => entries.get(key)?.data ?? null,
  };
}

/**
 * Tauri rejects with a plain string; everything else may reject with anything.
 * The old surfaces funnelled all of it into `console.error`, which the
 * production build strips, so a failure rendered as a silent empty state.
 * Every failure here ends up on screen instead.
 */
export function messageOf(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  if (error && typeof error === "object" && "message" in error) {
    return String((error as { message: unknown }).message);
  }
  return String(error);
}
