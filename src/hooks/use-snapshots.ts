"use client";

/**
 * Checkpoints and the per-device boot policy.
 *
 * The state lives in a store rather than in a collapsed section's body: a save
 * takes seconds, and folding the section shut mid-save must not lose the
 * answer.
 *
 * The single constraint that shapes everything here is that snapshots and
 * `-read-only` are mutually exclusive. That decision is never made from
 * `device.read_only` by hand; it comes from `BootPolicyView.availability`,
 * which is the same verdict the backend refuses on.
 */

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useSyncExternalStore } from "react";
import { describeError } from "@/hooks/use-ops";
import { startHeadless } from "@/hooks/use-settings";
import { invokeList } from "@/lib/ipc";
import type { Device } from "@/types/device";
import {
  type ArchiveInspection,
  type ArchiveManifest,
  type ArchiveProgress,
  type BootPolicy,
  type BootPolicyView,
  EVENT_ARCHIVE_PROGRESS,
  type ImportReport,
  importJob,
  type Snapshot,
  type WipeReport,
} from "@/types/snapshot";

export interface DeviceSnapshots {
  snapshots: Snapshot[];
  policy: BootPolicyView | null;
  /** True until the first read for this device has settled, either way. */
  loading: boolean;
  /** A read that is refreshing data already on screen. */
  refreshing: boolean;
  error: string | null;
  /** The verb in flight: `save`, `load:<name>`, `delete:<name>`, `policy`, `wipe`. */
  busy: string | null;
  /** The checkpoint that just landed, for one beat of arrival motion. */
  lastSaved: string | null;
  /** The checkpoint just restored, for the travel back up the timeline. */
  lastRestored: string | null;
  wipe: WipeReport | null;
  /** An export or import started from this device's section. */
  transfer: Transfer | null;
}

/** A snapshot archive moving, and how it ended. */
export type Transfer =
  | {
      kind: "export";
      job: string;
      name: string;
      destination: string;
      doneBytes: number;
      totalBytes: number;
      state: "running" | "cancelling";
    }
  | {
      kind: "import";
      job: string;
      archive: string;
      doneBytes: number;
      totalBytes: number;
      state: "running" | "cancelling";
    }
  | { kind: "export"; state: "done"; manifest: ArchiveManifest; path: string }
  | { kind: "import"; state: "done"; report: ImportReport }
  | { kind: "export" | "import"; state: "failed"; message: string };

const BLANK: DeviceSnapshots = {
  snapshots: [],
  policy: null,
  loading: true,
  refreshing: false,
  error: null,
  busy: null,
  lastSaved: null,
  lastRestored: null,
  wipe: null,
  transfer: null,
};

let store: Record<string, DeviceSnapshots> = {};
const listeners = new Set<() => void>();
const snapshot = () => store;
/** `deviceId → deviceId:status` of the last read, so two mounts read once. */
const lastRead = new Map<string, string>();

function emit() {
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function patch(deviceId: string, next: Partial<DeviceSnapshots>) {
  store = {
    ...store,
    [deviceId]: { ...(store[deviceId] ?? BLANK), ...next },
  };
  emit();
}

async function read(deviceId: string): Promise<void> {
  const existing = store[deviceId];
  patch(deviceId, {
    loading: existing?.policy == null && !existing?.snapshots.length,
    refreshing: true,
  });

  const [list, policy] = await Promise.allSettled([
    invokeList<Snapshot>("list_snapshots", { deviceId }),
    invoke<BootPolicyView>("get_boot_policy", { deviceId }),
  ]);

  const failure =
    list.status === "rejected"
      ? describeError(list.reason)
      : policy.status === "rejected"
        ? describeError(policy.reason)
        : null;

  patch(deviceId, {
    snapshots:
      list.status === "fulfilled" ? list.value : (existing?.snapshots ?? []),
    policy:
      policy.status === "fulfilled" ? policy.value : (existing?.policy ?? null),
    loading: false,
    refreshing: false,
    error: failure,
  });
}

/* -------------------------------------------------------------------------
 * Actions
 *
 * Plain functions, not hooks, so a palette command can run one without a
 * component — the hook below only binds them to a device id.
 * ---------------------------------------------------------------------- */

export async function saveSnapshotFor(
  deviceId: string,
  name: string,
): Promise<Snapshot | null> {
  patch(deviceId, { busy: "save", error: null });
  try {
    const saved = await invoke<Snapshot>("save_snapshot", { deviceId, name });
    patch(deviceId, { busy: null, lastSaved: name });
    await read(deviceId);
    return saved;
  } catch (error) {
    patch(deviceId, { busy: null, error: describeError(error) });
    return null;
  }
}

export async function loadSnapshotFor(
  deviceId: string,
  name: string,
): Promise<boolean> {
  patch(deviceId, { busy: `load:${name}`, error: null });
  try {
    await invoke<void>("load_snapshot", { deviceId, name });
    patch(deviceId, { busy: null, lastRestored: name });
    return true;
  } catch (error) {
    patch(deviceId, { busy: null, error: describeError(error) });
    return false;
  }
}

async function deleteSnapshotFor(
  deviceId: string,
  name: string,
): Promise<boolean> {
  patch(deviceId, { busy: `delete:${name}`, error: null });
  try {
    await invoke<void>("delete_snapshot", { deviceId, name });
    patch(deviceId, { busy: null });
    await read(deviceId);
    return true;
  } catch (error) {
    patch(deviceId, { busy: null, error: describeError(error) });
    return false;
  }
}

export async function setBootPolicyFor(
  deviceId: string,
  policy: BootPolicy,
): Promise<boolean> {
  patch(deviceId, { busy: "policy", error: null });
  try {
    const view = await invoke<BootPolicyView>("set_boot_policy", {
      deviceId,
      policy,
    });
    patch(deviceId, { busy: null, policy: view });
    return true;
  } catch (error) {
    patch(deviceId, { busy: null, error: describeError(error) });
    return false;
  }
}

async function wipeDeviceFor(
  deviceId: string,
  deleteNamedSnapshots: boolean,
): Promise<WipeReport | null> {
  patch(deviceId, { busy: "wipe", error: null });
  try {
    const report = await invoke<WipeReport>("wipe_device", {
      deviceId,
      deleteNamedSnapshots,
    });
    patch(deviceId, { busy: null, wipe: report });
    await read(deviceId);
    return report;
  } catch (error) {
    patch(deviceId, { busy: null, error: describeError(error) });
    return null;
  }
}

/* -------------------------------------------------------------------------
 * Export and import
 * ---------------------------------------------------------------------- */

/** `job → device id`, so a progress event finds the section that started it. */
const jobs = new Map<string, string>();
let progressListener: Promise<() => void> | null = null;

function listenForProgress() {
  if (progressListener) return;
  progressListener = listen<ArchiveProgress>(
    EVENT_ARCHIVE_PROGRESS,
    (event) => {
      const { job, doneBytes, totalBytes } = event.payload;
      const deviceId = jobs.get(job);
      const transfer = deviceId ? store[deviceId]?.transfer : null;
      if (!deviceId || !transfer || !("job" in transfer)) return;
      if (transfer.job !== job) return;
      patch(deviceId, { transfer: { ...transfer, doneBytes, totalBytes } });
    },
  );
}

/** Write a checkpoint and its device's disks to `destination`. */
export async function exportSnapshotFor(
  deviceId: string,
  name: string,
  destination: string,
): Promise<boolean> {
  listenForProgress();
  jobs.set(deviceId, deviceId);
  patch(deviceId, {
    error: null,
    transfer: {
      kind: "export",
      job: deviceId,
      name,
      destination,
      doneBytes: 0,
      totalBytes: 0,
      state: "running",
    },
  });
  try {
    const manifest = await invoke<ArchiveManifest>("export_snapshot", {
      deviceId,
      name,
      destination,
    });
    patch(deviceId, {
      transfer: { kind: "export", state: "done", manifest, path: destination },
    });
    return true;
  } catch (error) {
    patch(deviceId, {
      transfer: {
        kind: "export",
        state: "failed",
        message: describeError(error),
      },
    });
    return false;
  } finally {
    jobs.delete(deviceId);
  }
}

/** What an archive holds, and whether it can become a device here. */
export function inspectArchive(archive: string): Promise<ArchiveInspection> {
  return invoke<ArchiveInspection>("inspect_snapshot_archive", { archive });
}

/** Make a new device from an archive. The section of `deviceId` shows it. */
export async function importArchiveFor(
  deviceId: string,
  archive: string,
  displayName: string | null,
): Promise<ImportReport | null> {
  listenForProgress();
  const job = importJob(archive);
  jobs.set(job, deviceId);
  patch(deviceId, {
    error: null,
    transfer: {
      kind: "import",
      job,
      archive,
      doneBytes: 0,
      totalBytes: 0,
      state: "running",
    },
  });
  try {
    // The emulator checks the snapshot with the flags the device starts with.
    const report = await invoke<ImportReport>("import_snapshot", {
      args: { archive, displayName, headless: startHeadless() },
    });
    patch(deviceId, { transfer: { kind: "import", state: "done", report } });
    return report;
  } catch (error) {
    patch(deviceId, {
      transfer: {
        kind: "import",
        state: "failed",
        message: describeError(error),
      },
    });
    return null;
  } finally {
    jobs.delete(job);
  }
}

/** Stop the export or import running for this device's section. */
export async function cancelTransferFor(deviceId: string): Promise<void> {
  const transfer = store[deviceId]?.transfer;
  if (!transfer || !("job" in transfer)) return;
  patch(deviceId, { transfer: { ...transfer, state: "cancelling" } });
  try {
    await invoke<boolean>("cancel_snapshot_archive", { job: transfer.job });
  } catch {
    // A transfer that already ended cannot be cancelled; its own answer is
    // already on its way.
  }
}

/** Forget a finished transfer, so the section returns to rest. */
export function dismissTransferFor(deviceId: string) {
  patch(deviceId, { transfer: null });
}

/** The four states of one device's checkpoints, plus the verbs, bound. */
export function useSnapshots(device: Device | null) {
  const all = useSyncExternalStore(subscribe, snapshot, snapshot);
  const deviceId = device?.id ?? null;
  const view = deviceId ? (all[deviceId] ?? BLANK) : BLANK;

  // One read per device per status. A checkpoint can only be taken while the
  // device runs, and the list the console reports changes when it starts or
  // stops — so the read repeats when the device's own status changes, never on
  // a timer, and never twice for the same state.
  const status = device?.status ?? null;
  useEffect(() => {
    if (!deviceId || status === null) return;
    const key = `${deviceId}:${status}`;
    if (lastRead.get(deviceId) === key) return;
    lastRead.set(deviceId, key);
    void read(deviceId);
  }, [deviceId, status]);

  const reload = useCallback(() => {
    if (deviceId) void read(deviceId);
  }, [deviceId]);

  const save = useCallback(
    (name: string) =>
      deviceId ? saveSnapshotFor(deviceId, name) : Promise.resolve(null),
    [deviceId],
  );

  const restore = useCallback(
    (name: string) =>
      deviceId ? loadSnapshotFor(deviceId, name) : Promise.resolve(false),
    [deviceId],
  );

  const remove = useCallback(
    (name: string) =>
      deviceId ? deleteSnapshotFor(deviceId, name) : Promise.resolve(false),
    [deviceId],
  );

  const choose = useCallback(
    (policy: BootPolicy) =>
      deviceId ? setBootPolicyFor(deviceId, policy) : Promise.resolve(false),
    [deviceId],
  );

  const factoryReset = useCallback(
    (deleteNamedSnapshots: boolean) =>
      deviceId
        ? wipeDeviceFor(deviceId, deleteNamedSnapshots)
        : Promise.resolve(null),
    [deviceId],
  );

  /** Clear the one-beat markers once their motion has played. */
  const settle = useCallback(() => {
    if (!deviceId) return;
    patch(deviceId, { lastSaved: null, lastRestored: null });
  }, [deviceId]);

  return {
    ...view,
    reload,
    save,
    restore,
    remove,
    choose,
    factoryReset,
    settle,
  };
}

/** The checkpoints already read for a device, without triggering a read. */
function peekSnapshots(deviceId: string | null): Snapshot[] {
  if (!deviceId) return [];
  return store[deviceId]?.snapshots ?? [];
}

/**
 * Whether a device may use snapshots at all, without triggering a read.
 *
 * The backend's own verdict when it has been asked for, and the device record's
 * `read_only` flag only as the fallback before the first read lands — so a
 * palette command is never offered for a device the emulator would refuse.
 */
export function peekAvailability(device: Device | null): boolean {
  if (!device) return false;
  const known = store[device.id]?.policy?.availability.available;
  return known ?? !device.read_only;
}

/** The newest named checkpoint already read for a device, if there is one. */
export function peekNewestNamed(deviceId: string | null): Snapshot | null {
  return (
    peekSnapshots(deviceId)
      .filter((row) => !row.isQuickboot && row.name !== "default_boot")
      .sort((a, b) =>
        (b.createdAt ?? "").localeCompare(a.createdAt ?? ""),
      )[0] ?? null
  );
}
