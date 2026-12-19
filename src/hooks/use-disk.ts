"use client";

import { invoke } from "@tauri-apps/api/core";
import { useCallback, useMemo, useState, useSyncExternalStore } from "react";

import {
  createResource,
  messageOf,
} from "@/components/inspector/device/resource";
import { invokeList } from "@/lib/ipc";
import type { DiskInfo, GuestResizeOutcome, ResizeOutcome } from "@/types/avd";

/** `disk_info` — a `qemu-img info` per image, so it is cached per device. */
export const diskResource = createResource<DiskInfo>((id) =>
  invoke<DiskInfo>("disk_info", { id }),
);

/* -------------------------------------------------------------------------
 * The pending growth
 *
 * A tier-1 growth is two operations with a reboot between them: the host phase
 * grows the qcow2 pair, and the guest phase runs `resize2fs` once the AVD is
 * back up. The backend records the gap in a marker file beside the AVD and
 * reports it in `DiskInfo.pending_previous_bytes`, so the "Finish" step shows
 * also after a restart, and for a resize started from the API.
 * ---------------------------------------------------------------------- */

export interface PendingGrowth {
  previousBytes: number;
  targetBytes: number;
}

/** The unfinished growth a disk reports. Pure. */
export function pendingFrom(info: DiskInfo | null): PendingGrowth | null {
  if (!info || info.pending_previous_bytes === null) return null;
  return {
    previousBytes: info.pending_previous_bytes,
    targetBytes: info.current_bytes,
  };
}

export interface DiskProgress {
  /** What the host phase did. Kept so reopening the section still shows it. */
  outcome: ResizeOutcome | null;
  guest: GuestResizeOutcome | null;
}

const EMPTY_PROGRESS: DiskProgress = {
  outcome: null,
  guest: null,
};

const progress = new Map<string, DiskProgress>();
const progressListeners = new Set<() => void>();

function emitProgress() {
  for (const listener of progressListeners) listener();
}

function patchProgress(id: string, patch: Partial<DiskProgress>) {
  const current = progress.get(id) ?? EMPTY_PROGRESS;
  progress.set(id, { ...current, ...patch });
  emitProgress();
}

function subscribeProgress(listener: () => void) {
  progressListeners.add(listener);
  return () => {
    progressListeners.delete(listener);
  };
}

/* -------------------------------------------------------------------------
 * Sizes
 * ---------------------------------------------------------------------- */

export const GIB = 1024 * 1024 * 1024;

/**
 * How far this control lets one operation grow the partition.
 *
 * The backend has no ceiling; this one exists so the capacity figure stays a
 * REAL proportional drawing. Fixing the scale at four times the current size
 * is what lets the existing partition keep exactly the same pixel width while
 * the new capacity extends past it — which is the whole point of the figure.
 * A larger disk is two operations, and each one is drawn honestly.
 */
export function growthCeiling(currentBytes: number): number {
  return Math.max(currentBytes * 4, 24 * GIB);
}

/** Whole GiB, rounded up — every GiB is a multiple of the 4096-byte alignment. */
export function gibCeil(bytes: number): number {
  return Math.ceil(bytes / GIB);
}

/* -------------------------------------------------------------------------
 * The hook
 * ---------------------------------------------------------------------- */

export type DiskAction = "resize" | "finish" | "rollback";

/* -------------------------------------------------------------------------
 * The three writes, callable without a component
 *
 * The command palette runs the same operations the section does, so they live
 * outside the hook and the hook only wraps them in its own busy and error
 * state. One implementation, one place the pending record is updated.
 * ---------------------------------------------------------------------- */

/** The unfinished growth already read for a device, without subscribing. */
export function peekPending(deviceId: string): PendingGrowth | null {
  return pendingFrom(diskResource.peek(deviceId));
}

/** The unfinished growth, live, from the disk read. */
export function usePending(
  deviceId: string | null,
  revision?: string,
): PendingGrowth | null {
  return pendingFrom(diskResource.useEntry(deviceId, undefined, revision).data);
}

async function resizeDisk(
  deviceId: string,
  targetBytes: number,
  allowWipe: boolean,
): Promise<ResizeOutcome> {
  const outcome = await invoke<ResizeOutcome>("resize_disk", {
    id: deviceId,
    targetBytes,
    allowWipe,
  });
  patchProgress(deviceId, { outcome, guest: null });
  await diskResource.reload(deviceId);
  return outcome;
}

export async function finishResize(
  deviceId: string,
): Promise<GuestResizeOutcome> {
  const guest = await invoke<GuestResizeOutcome>("finish_disk_resize", {
    id: deviceId,
  });
  patchProgress(deviceId, { guest });
  await diskResource.reload(deviceId);
  return guest;
}

export async function rollbackResize(deviceId: string): Promise<string[]> {
  const pending = peekPending(deviceId);
  if (!pending) {
    throw new Error("There is no unfinished resize to undo.");
  }
  const steps = await invokeList<string>("rollback_disk_resize", {
    id: deviceId,
    previousBytes: pending.previousBytes,
  });
  patchProgress(deviceId, { outcome: null, guest: null });
  await diskResource.reload(deviceId);
  return steps;
}

export interface DiskView {
  info: DiskInfo | null;
  loading: boolean;
  error: string | null;
  reload: () => Promise<void>;
  pending: PendingGrowth | null;
  outcome: ResizeOutcome | null;
  guest: GuestResizeOutcome | null;
  busy: DiskAction | null;
  /** Which step failed, and why. Never swallowed into the console. */
  actionError: { action: DiskAction; message: string } | null;
  clearActionError: () => void;
  resize: (targetBytes: number, allowWipe: boolean) => Promise<ResizeOutcome>;
  finish: () => Promise<GuestResizeOutcome>;
  rollback: () => Promise<string[]>;
}

export function useDisk(
  deviceId: string | null,
  enabled = true,
  revision?: string,
): DiskView {
  const key = enabled ? deviceId : null;
  const disk = diskResource.useEntry(key, undefined, revision);
  const [busy, setBusy] = useState<DiskAction | null>(null);
  const [actionError, setActionError] = useState<{
    action: DiskAction;
    message: string;
  } | null>(null);

  const read = useCallback(
    () =>
      deviceId ? (progress.get(deviceId) ?? EMPTY_PROGRESS) : EMPTY_PROGRESS,
    [deviceId],
  );
  const local = useSyncExternalStore(subscribeProgress, read, read);

  const run = useCallback(
    async <T>(action: DiskAction, work: () => Promise<T>): Promise<T> => {
      setBusy(action);
      setActionError(null);
      try {
        return await work();
      } catch (error) {
        const message = messageOf(error);
        setActionError({ action, message });
        throw new Error(message);
      } finally {
        setBusy(null);
      }
    },
    [],
  );

  const resize = useCallback(
    (targetBytes: number, allowWipe: boolean) =>
      run("resize", () => {
        if (!deviceId) throw new Error("no device");
        return resizeDisk(deviceId, targetBytes, allowWipe);
      }),
    [deviceId, run],
  );

  const finish = useCallback(
    () =>
      run("finish", () => {
        if (!deviceId) throw new Error("no device");
        return finishResize(deviceId);
      }),
    [deviceId, run],
  );

  const rollback = useCallback(
    () =>
      run("rollback", () => {
        if (!deviceId) throw new Error("no device");
        return rollbackResize(deviceId);
      }),
    [deviceId, run],
  );

  return useMemo(
    () => ({
      info: disk.data,
      loading: disk.loading && disk.data === null,
      error: disk.error,
      reload: disk.reload,
      pending: pendingFrom(disk.data),
      outcome: local.outcome,
      guest: local.guest,
      busy,
      actionError,
      clearActionError: () => setActionError(null),
      resize,
      finish,
      rollback,
    }),
    [
      disk.data,
      disk.loading,
      disk.error,
      disk.reload,
      local.outcome,
      local.guest,
      busy,
      actionError,
      resize,
      finish,
      rollback,
    ],
  );
}
