/**
 * Pure rules for sync groups on this side of the wire. The backend checks a
 * group again when it stores it.
 */

import type { GroupSpec, SyncGroup } from "@/types/stream";

/**
 * The group a device drives now: an enabled group that has the device as its
 * leader and at least one follower that receives. `null` when there is none.
 */
export function drivenGroup(
  groups: readonly SyncGroup[],
  deviceId: string,
): SyncGroup | null {
  return (
    groups.find(
      (group) =>
        group.enabled &&
        group.leaderId === deviceId &&
        !group.pausedIds.includes(deviceId) &&
        group.followerIds.some((id) => !group.pausedIds.includes(id)),
    ) ?? null
  );
}

/**
 * A group from a selection: the focused device leads, the rest follow.
 * `null` when fewer than two devices are selected.
 */
export function specFromSelection(
  selectedIds: readonly string[],
  focusedId: string | null,
  name: string,
): GroupSpec | null {
  const unique = [...new Set(selectedIds)];
  if (unique.length < 2) return null;
  const leaderId =
    focusedId && unique.includes(focusedId) ? focusedId : unique[0];
  return {
    name,
    leaderId,
    followerIds: unique.filter((id) => id !== leaderId),
    policy: "scaleToEachDevice",
  };
}
