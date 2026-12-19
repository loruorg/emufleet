"use client";

import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useSyncExternalStore } from "react";

import { drivenGroup } from "@/components/fleet/sync-model";
import { invokeList } from "@/lib/ipc";
import type { GroupSpec, SyncGroup } from "@/types/stream";

/**
 * The sync groups, read from the backend and kept in one place, so the
 * groups screen and the input of a leading device agree.
 */

let groups: SyncGroup[] = [];
let loaded: Promise<void> | null = null;
const listeners = new Set<() => void>();

function publish(next: SyncGroup[]) {
  groups = next;
  for (const listener of listeners) listener();
}

function replace(group: SyncGroup) {
  const known = groups.some((item) => item.id === group.id);
  publish(
    known
      ? groups.map((item) => (item.id === group.id ? group : item))
      : [...groups, group],
  );
}

/** Read the groups again. A device delete prunes them on the backend. */
export function reloadSyncGroups(): Promise<void> {
  loaded = invokeList<SyncGroup>("list_sync_groups").then(publish, () => {
    loaded = null;
  });
  return loaded;
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

const snapshot = () => groups;

/** Every sync group. Read on first use. */
export function useSyncGroups(): SyncGroup[] {
  useEffect(() => {
    if (!loaded) void reloadSyncGroups();
  }, []);
  return useSyncExternalStore(subscribe, snapshot, snapshot);
}

/** The id of the group this device drives now, or `null`. */
export function useDrivenGroup(deviceId: string): string | null {
  useEffect(() => {
    if (!loaded) void reloadSyncGroups();
  }, []);
  const select = useCallback(
    () => drivenGroup(groups, deviceId)?.id ?? null,
    [deviceId],
  );
  return useSyncExternalStore(subscribe, select, select);
}

export async function createSyncGroup(spec: GroupSpec): Promise<SyncGroup> {
  const group = await invoke<SyncGroup>("create_sync_group", { spec });
  replace(group);
  return group;
}

/** Pause or resume a whole group, or one member with `deviceId`. */
export async function setSyncEnabled(
  groupId: string,
  enabled: boolean,
  deviceId?: string,
): Promise<void> {
  replace(
    await invoke<SyncGroup>("set_sync_enabled", {
      groupId,
      enabled,
      deviceId: deviceId ?? null,
    }),
  );
}

export async function deleteSyncGroup(groupId: string): Promise<void> {
  await invoke("delete_sync_group", { groupId });
  publish(groups.filter((group) => group.id !== groupId));
}
