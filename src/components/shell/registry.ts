"use client";

import { useCallback, useEffect, useMemo, useSyncExternalStore } from "react";

/**
 * The registration mechanism every surface plugs into.
 *
 * Eight surfaces are built in parallel on top of this shell, so nothing may
 * require editing one shared component to add a pane, an inspector section or
 * a command. Instead each registry is an external store: a surface calls
 * `register(...)` — at module scope for a static entry, or through the hook
 * for one that depends on live state — and every consumer re-renders.
 *
 * Entries are always returned sorted by `order` then `id`, so two surfaces
 * registering in a racing order still produce the same UI.
 */

export interface RegistryEntry {
  /** Unique. A second registration under the same id replaces the first. */
  id: string;
  /** Lower sorts first. Default 100. */
  order?: number;
}

export interface Registry<T extends RegistryEntry> {
  /** Add or replace entries. Returns a function that removes exactly these. */
  register: (...entries: T[]) => () => void;
  /** Live, sorted entries. Safe during server render (returns the snapshot). */
  useEntries: () => readonly T[];
  /** Register for the lifetime of the calling component. */
  useRegister: (entries: T[] | null | undefined, deps: unknown[]) => void;
  /** Non-reactive read, for event handlers. */
  read: () => readonly T[];
}

export function createRegistry<T extends RegistryEntry>(): Registry<T> {
  const items = new Map<string, T>();
  const listeners = new Set<() => void>();
  let snapshot: readonly T[] = [];

  const rebuild = () => {
    snapshot = [...items.values()].sort(
      (a, b) => (a.order ?? 100) - (b.order ?? 100) || a.id.localeCompare(b.id),
    );
  };

  const emit = () => {
    rebuild();
    for (const listen of listeners) listen();
  };

  const register = (...entries: T[]) => {
    for (const entry of entries) items.set(entry.id, entry);
    emit();
    return () => {
      let changed = false;
      for (const entry of entries) {
        if (items.get(entry.id) === entry) {
          items.delete(entry.id);
          changed = true;
        }
      }
      if (changed) emit();
    };
  };

  const subscribe = (listener: () => void) => {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  };

  const read = () => snapshot;

  // biome-ignore lint/correctness/noComponentHookFactories: registries are created once at module scope, so the hook identity is stable.
  const useEntries = () => useSyncExternalStore(subscribe, read, read);

  // biome-ignore lint/correctness/noComponentHookFactories: registries are created once at module scope, so the hook identity is stable.
  const useRegister = (entries: T[] | null | undefined, deps: unknown[]) => {
    // The dependency array is the caller's contract; entries are rebuilt from
    // it, which is what lets a surface register commands that close over live
    // state without re-registering on every render.
    // biome-ignore lint/correctness/useExhaustiveDependencies: deps are the caller's declared inputs.
    const stable = useMemo(() => entries ?? [], deps);
    const run = useCallback(() => {
      if (stable.length === 0) return () => {};
      return register(...stable);
    }, [stable]);

    useEffect(() => run(), [run]);
  };

  return { register, useEntries, useRegister, read };
}
