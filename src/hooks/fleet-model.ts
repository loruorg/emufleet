/**
 * Pure merge rules for the fleet store.
 *
 * The backend sends a status event for each active device on each watcher
 * tick, and most events repeat the last one. These rules keep the old object
 * when nothing changed, so a selector that reads it returns the same value
 * and no component renders again.
 */

import type { Device, DeviceStatusEvent } from "@/types/device";

/** Two plain JSON values with the same content. */
function sameJson(a: unknown, b: unknown): boolean {
  return a === b || JSON.stringify(a) === JSON.stringify(b);
}

/** True when `next` says nothing that `previous` did not say already. */
export function sameEvent(
  previous: DeviceStatusEvent | undefined,
  next: DeviceStatusEvent,
): boolean {
  return previous !== undefined && sameJson(previous, next);
}

/**
 * A new device list that keeps each unchanged device object, and the old
 * array itself when no device changed.
 */
export function mergeDevices(previous: Device[], next: Device[]): Device[] {
  const byId = new Map(previous.map((device) => [device.id, device]));
  let changed = previous.length !== next.length;
  const merged = next.map((device, index) => {
    const old = byId.get(device.id);
    if (old && sameJson(old, device)) {
      if (previous[index] !== old) changed = true;
      return old;
    }
    changed = true;
    return device;
  });
  return changed ? merged : previous;
}

/** The list with one device patched from its status event. */
export function applyStatus(
  devices: Device[],
  event: DeviceStatusEvent,
): Device[] {
  let changed = false;
  const next = devices.map((device) => {
    if (device.id !== event.id) return device;
    if (
      device.status === event.status &&
      device.port === event.port &&
      device.error_message === event.error_message
    ) {
      return device;
    }
    changed = true;
    return {
      ...device,
      status: event.status,
      port: event.port,
      error_message: event.error_message,
    };
  });
  return changed ? next : devices;
}

/** The ids in list order, as one string: changes only when membership does. */
export function idsKey(devices: Device[]): string {
  return devices.map((device) => device.id).join("\n");
}
