"use client";

/**
 * The installed-app list, its details, and the five package verbs.
 *
 * ## Why the state lives outside React
 *
 * An inspector section unmounts the moment it is collapsed, and the log pane
 * mounts and stays. A package list held in component state would be re-read
 * from the device every time a user folded a section shut and opened it again —
 * two `adb shell pm list packages` round trips per glance. The store below is a
 * module-scope cache keyed by device and filter, so collapsing is free and the
 * data is shared by every surface that asks for it.
 *
 * ## Every read has four states
 *
 * `idle` (never asked), `loading`, `ready` and `error` are all distinct, and
 * `ready` with an empty list is NOT the same as `idle`. The old UI collapsed
 * them and rendered "nothing installed" during the first read, which is a lie
 * told at exactly the moment the user is least able to check it.
 */

import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useMemo, useSyncExternalStore } from "react";
import { invokeList } from "@/lib/ipc";
import type {
  LaunchResult,
  PackageDetails,
  PackageEntry,
  PackageFilter,
  UninstallOutcome,
  VerbOutcome,
} from "@/types/apps";

export type ReadState = "idle" | "loading" | "ready" | "error";

export interface PackageList {
  state: ReadState;
  entries: PackageEntry[];
  /** What went wrong, verbatim from the backend. Never swallowed. */
  error: string | null;
  /** When the list last landed, so a caller can say how stale it is. */
  readAt: number | null;
}

const EMPTY: PackageList = {
  state: "idle",
  entries: [],
  error: null,
  readAt: null,
};

/* -------------------------------------------------------------------------
 * Store
 * ---------------------------------------------------------------------- */

const lists = new Map<string, PackageList>();
const inFlight = new Set<string>();
const listeners = new Set<() => void>();

function keyFor(deviceId: string, filter: PackageFilter): string {
  return `${deviceId}::${filter}`;
}

function emit() {
  for (const listener of listeners) listener();
}

function put(key: string, value: PackageList) {
  lists.set(key, value);
  emit();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Drop every cached list for a device, so the next read hits the device. */
export function invalidatePackages(deviceId: string) {
  let changed = false;
  for (const key of [...lists.keys()]) {
    if (key.startsWith(`${deviceId}::`)) {
      lists.delete(key);
      changed = true;
    }
  }
  if (changed) emit();
}

async function load(deviceId: string, filter: PackageFilter, force: boolean) {
  const key = keyFor(deviceId, filter);
  if (inFlight.has(key)) return;
  const current = lists.get(key);
  if (!force && current && current.state === "ready") return;

  inFlight.add(key);
  put(key, {
    state: "loading",
    entries: current?.entries ?? [],
    error: null,
    readAt: current?.readAt ?? null,
  });

  try {
    const entries = await invokeList<PackageEntry>("list_packages", {
      id: deviceId,
      filter,
      withUid: true,
    });
    // `pm list packages` answers in install order, which is meaningless to a
    // person. Name order is the only order a human can binary-search.
    entries.sort((a, b) => a.name.localeCompare(b.name));
    put(key, { state: "ready", entries, error: null, readAt: Date.now() });
  } catch (error) {
    put(key, {
      state: "error",
      entries: [],
      error: String(error),
      readAt: current?.readAt ?? null,
    });
  } finally {
    inFlight.delete(key);
  }
}

/* -------------------------------------------------------------------------
 * The list
 * ---------------------------------------------------------------------- */

export interface UsePackagesResult extends PackageList {
  reload: () => void;
}

/**
 * The package list for one device under one filter.
 *
 * `enabled` is how a caller says "this device is not running, do not ask" —
 * the read is skipped entirely rather than firing and failing, so a stopped
 * device shows its own state instead of an error the user cannot act on.
 */
export function usePackages(
  deviceId: string | null,
  filter: PackageFilter,
  enabled: boolean,
): UsePackagesResult {
  const key = deviceId ? keyFor(deviceId, filter) : null;

  const snapshot = useSyncExternalStore(
    subscribe,
    () => (key ? (lists.get(key) ?? EMPTY) : EMPTY),
    () => EMPTY,
  );

  useEffect(() => {
    if (!deviceId || !enabled) return;
    void load(deviceId, filter, false);
  }, [deviceId, filter, enabled]);

  const reload = useCallback(() => {
    if (!deviceId) return;
    void load(deviceId, filter, true);
  }, [deviceId, filter]);

  return useMemo(
    () => ({ ...snapshot, reload }),
    [snapshot, reload],
  ) as UsePackagesResult;
}

/* -------------------------------------------------------------------------
 * Details
 * ---------------------------------------------------------------------- */

const details = new Map<
  string,
  PackageList & { info: PackageDetails | null }
>();

export interface UsePackageDetailsResult {
  state: ReadState;
  info: PackageDetails | null;
  error: string | null;
}

/**
 * `dumpsys package <pkg>` for one app.
 *
 * `installed: false` comes back as a normal answer rather than an error,
 * because `dumpsys` exits 0 for a package it has never heard of.
 */
export function usePackageDetails(
  deviceId: string | null,
  packageName: string | null,
): UsePackageDetailsResult {
  const key = deviceId && packageName ? `${deviceId}::${packageName}` : null;

  const snapshot = useSyncExternalStore(
    subscribe,
    () => (key ? (details.get(key) ?? null) : null),
    () => null,
  );

  // `snapshot` is a dependency so a verb that marks the detail stale reads it
  // again. The old facts stay on screen while it does.
  useEffect(() => {
    void snapshot;
    if (!deviceId || !packageName) return;
    const cacheKey = `${deviceId}::${packageName}`;
    const known = details.get(cacheKey);
    if ((known && known.state !== "idle") || inFlight.has(cacheKey)) return;
    inFlight.add(cacheKey);
    details.set(cacheKey, {
      ...EMPTY,
      state: "loading",
      info: known?.info ?? null,
    });
    emit();
    invoke<PackageDetails>("package_details", {
      id: deviceId,
      package: packageName,
    })
      .then((info) => {
        details.set(cacheKey, {
          ...EMPTY,
          state: "ready",
          info,
          readAt: Date.now(),
        });
      })
      .catch((error: unknown) => {
        details.set(cacheKey, {
          ...EMPTY,
          state: "error",
          info: null,
          error: String(error),
        });
      })
      .finally(() => {
        inFlight.delete(cacheKey);
        emit();
      });
  }, [deviceId, packageName, snapshot]);

  return useMemo(
    () => ({
      state: snapshot?.state ?? "idle",
      info: snapshot?.info ?? null,
      error: snapshot?.error ?? null,
    }),
    [snapshot],
  );
}

/**
 * Mark one package's cached detail stale, after a verb that changed it. The
 * facts stay until the new read lands.
 */
function invalidateDetails(deviceId: string, packageName?: string) {
  let changed = false;
  for (const [key, entry] of [...details.entries()]) {
    if (
      key.startsWith(`${deviceId}::`) &&
      (!packageName || key === `${deviceId}::${packageName}`)
    ) {
      details.set(key, { ...entry, state: "idle" });
      changed = true;
    }
  }
  if (changed) emit();
}

/* -------------------------------------------------------------------------
 * The verbs
 * ---------------------------------------------------------------------- */

export type PackageVerb =
  "launch" | "forceStop" | "clearData" | "uninstall" | "enable" | "disable";

/** What a verb did, flattened so one caller can render every outcome. */
export interface VerbResult {
  verb: PackageVerb;
  package: string;
  ok: boolean;
  /** A sentence for the user. Never a bare code. */
  message: string;
  /** Everything the device printed. Kept behind a disclosure. */
  raw: string | null;
}

export async function runPackageVerb(
  deviceId: string,
  verb: PackageVerb,
  packageName: string,
): Promise<VerbResult> {
  switch (verb) {
    case "launch": {
      const result = await invoke<LaunchResult>("launch_package", {
        id: deviceId,
        package: packageName,
      });
      return {
        verb,
        package: packageName,
        ok: result.outcome.started,
        message: result.message,
        raw: result.outcome.error ?? result.outcome.warning,
      };
    }
    case "uninstall": {
      const result = await invoke<UninstallOutcome>("uninstall_package", {
        id: deviceId,
        package: packageName,
        keepData: false,
      });
      invalidatePackages(deviceId);
      invalidateDetails(deviceId, packageName);
      return {
        verb,
        package: packageName,
        ok: result.success,
        message: result.diagnosis.summary,
        raw: result.diagnosis.raw,
      };
    }
    case "enable":
    case "disable": {
      const result = await invoke<VerbOutcome>("set_package_enabled", {
        id: deviceId,
        package: packageName,
        enabled: verb === "enable",
      });
      invalidatePackages(deviceId);
      invalidateDetails(deviceId, packageName);
      return flatten(verb, packageName, result);
    }
    case "clearData": {
      const result = await invoke<VerbOutcome>("clear_package_data", {
        id: deviceId,
        package: packageName,
        cacheOnly: false,
      });
      invalidateDetails(deviceId, packageName);
      return flatten(verb, packageName, result);
    }
    default: {
      const result = await invoke<VerbOutcome>("force_stop_package", {
        id: deviceId,
        package: packageName,
        confirm: true,
      });
      return flatten(verb, packageName, result);
    }
  }
}

/** Grant or revoke one runtime permission, then read the app again. */
export async function setPackagePermission(
  deviceId: string,
  packageName: string,
  permission: string,
  granted: boolean,
): Promise<VerbOutcome> {
  try {
    return await invoke<VerbOutcome>("set_package_permission", {
      id: deviceId,
      package: packageName,
      permission,
      granted,
    });
  } finally {
    invalidateDetails(deviceId, packageName);
  }
}

function flatten(
  verb: PackageVerb,
  packageName: string,
  outcome: VerbOutcome,
): VerbResult {
  return {
    verb,
    package: packageName,
    ok: outcome.succeeded,
    message: outcome.message,
    raw: outcome.raw,
  };
}
