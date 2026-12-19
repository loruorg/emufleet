"use client";

import { invoke } from "@tauri-apps/api/core";
import { useCallback, useMemo, useState } from "react";

import {
  createResource,
  messageOf,
} from "@/components/inspector/device/resource";
import type {
  DeviceHardware,
  HardwareLimits,
  HardwareSettings,
} from "@/types/avd";

/* -------------------------------------------------------------------------
 * The two reads
 * ---------------------------------------------------------------------- */

/** `read_device_hardware` — config.ini plus the lock probe. Shared per device. */
export const hardwareResource = createResource<DeviceHardware>((id) =>
  invoke<DeviceHardware>("read_device_hardware", { id }),
);

/** `device_hardware_limits` — the bands a control must offer. */
export const limitsResource = createResource<HardwareLimits>((id) =>
  invoke<HardwareLimits>("device_hardware_limits", { id }),
);

/* -------------------------------------------------------------------------
 * The clamp mirror
 *
 * The emulator silently rewrites `hw.ramSize` and `vm.heapSize` at every
 * launch. The backend reports what it WILL run with for the values already on
 * disk (`DeviceHardware.effective`), but the brief is to show the clamp as the
 * user types, before anything is saved — so the arithmetic is mirrored here,
 * verbatim from `src-tauri/src/avd/limits.rs::apply_clamps`.
 * ---------------------------------------------------------------------- */

/** The ceiling the emulator applies when either side is 32-bit. */
const RAM_CAP_32BIT_MB = 4096;
/** `min(4 * min_heap, 576)` — no AVD ends up above this. */
const MAX_VM_HEAP_MB = 576;

/** One silent rewrite, as an i18n key plus its interpolation values. */
export interface ClampNote {
  /** Stable react key. */
  id: string;
  /** Key under `deviceInspector.hardware.notes`. */
  key: string;
  params: Record<string, string | number>;
}

export interface EffectiveHardware {
  ramMb: number;
  vmHeapMb: number;
  cores: number;
  notes: ClampNote[];
}

/** `max(hardware_min, ram / 4)` … `min(that * 4, 576)`, exactly as Rust does. */
function heapBand(ramMb: number): [number, number] {
  const min = Math.floor(ramMb / 4);
  return [min, Math.min(min * 4, MAX_VM_HEAP_MB)];
}

/**
 * What the emulator will really run with, and every place it disagreed.
 *
 * The order matters and is the emulator's own: clamp RAM into its band, clamp
 * the heap against that RAM, then let a heap that is still too large pull the
 * RAM back up — with the ceiling winning over the heap.
 */
export function previewClamps(input: {
  requestedRamMb: number;
  requestedHeapMb: number;
  requestedCores: number;
  apiLevel: number;
  limits: HardwareLimits;
}): EffectiveHardware {
  const { limits, apiLevel } = input;
  const notes: ClampNote[] = [];

  const floor = limits.ram_min_mb;
  const ceiling = limits.ram_max_mb;
  const requestedRam = Math.round(input.requestedRamMb);
  let ramMb = Math.min(Math.max(requestedRam, floor), ceiling);

  if (ramMb > requestedRam) {
    notes.push({
      id: "ram-raised",
      key: "ramRaised",
      params: { value: ramMb, api: apiLevel },
    });
  } else if (ramMb < requestedRam) {
    notes.push({
      id: "ram-lowered",
      key: "ramLowered",
      params: { value: ramMb, reason: "" },
    });
  }

  const [heapMin, heapMax] = heapBand(ramMb);
  const requestedHeap = Math.round(input.requestedHeapMb);
  const vmHeapMb = Math.min(Math.max(requestedHeap, heapMin), heapMax);
  if (vmHeapMb !== requestedHeap) {
    notes.push({
      id: "heap-moved",
      key: "heapMoved",
      params: { from: requestedHeap, to: vmHeapMb },
    });
  }

  const neededRam = vmHeapMb * 4;
  if (neededRam > ramMb) {
    const raised = Math.min(neededRam, ceiling);
    if (raised > ramMb) {
      ramMb = raised;
      notes.push({
        id: "ram-for-heap",
        key: "ramForHeap",
        params: { value: raised, heap: vmHeapMb },
      });
    }
  }

  const requestedCores = Math.round(input.requestedCores);
  const cores = Math.min(
    Math.max(requestedCores, limits.cores_min),
    limits.cores_max,
  );
  if (cores !== requestedCores) {
    notes.push({
      id: "cores-clamped",
      key: "coresClamped",
      params: { value: cores, min: limits.cores_min, max: limits.cores_max },
    });
  }

  return { ramMb, vmHeapMb, cores, notes };
}

/**
 * Which sentence explains a downward RAM move. The two ceilings are unrelated
 * and only one of them is the emulator's, so they are never reported as the
 * same thing.
 */
export function ceilingReasonKey(ceiling: number): {
  key: string;
  params: Record<string, number>;
} {
  return ceiling === RAM_CAP_32BIT_MB
    ? { key: "reason32Bit", params: { cap: RAM_CAP_32BIT_MB } }
    : { key: "reasonCeiling", params: { cap: ceiling } };
}

/* -------------------------------------------------------------------------
 * The hook
 * ---------------------------------------------------------------------- */

export function settingsEqual(
  a: HardwareSettings,
  b: HardwareSettings,
): boolean {
  return (
    a.ram_mb === b.ram_mb &&
    a.cores === b.cores &&
    a.width === b.width &&
    a.height === b.height &&
    a.density === b.density &&
    a.keyboard === b.keyboard &&
    a.sd_card === b.sd_card &&
    a.orientation === b.orientation &&
    a.gpu_mode === b.gpu_mode
  );
}

export interface DeviceHardwareView {
  hardware: DeviceHardware | null;
  limits: HardwareLimits | null;
  /** True only while nothing has arrived yet, so a cold start is never empty. */
  loading: boolean;
  /** A sentence naming what failed, or null. */
  error: string | null;
  reload: () => Promise<void>;
  save: (settings: HardwareSettings) => Promise<DeviceHardware>;
  saving: boolean;
  saveError: string | null;
  clearSaveError: () => void;
}

/**
 * One device's hardware, its limits, and the writer.
 *
 * `enabled` is false while the section is collapsed AND nothing else needs the
 * data, so a closed section costs no process spawn.
 */
export function useDeviceHardware(
  deviceId: string | null,
  enabled = true,
  revision?: string,
): DeviceHardwareView {
  const key = enabled ? deviceId : null;
  const hardware = hardwareResource.useEntry(key, undefined, revision);
  const limits = limitsResource.useEntry(key);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);

  const save = useCallback(
    async (settings: HardwareSettings) => {
      if (!deviceId) throw new Error("no device");
      setSaving(true);
      setSaveError(null);
      try {
        const next = await invoke<DeviceHardware>("update_device_hardware", {
          id: deviceId,
          settings,
        });
        hardwareResource.set(deviceId, next);
        // The RAM band the backend reports depends on the RAM now in
        // config.ini, so the limits are stale the moment RAM changes.
        void limitsResource.reload(deviceId);
        return next;
      } catch (error) {
        const message = messageOf(error);
        setSaveError(message);
        throw new Error(message);
      } finally {
        setSaving(false);
      }
    },
    [deviceId],
  );

  const reload = useCallback(async () => {
    await Promise.all([hardware.reload(), limits.reload()]);
  }, [hardware.reload, limits.reload]);

  return useMemo(
    () => ({
      hardware: hardware.data,
      limits: limits.data,
      loading:
        (hardware.loading && hardware.data === null) ||
        (limits.loading && limits.data === null),
      error: hardware.error ?? limits.error,
      reload,
      save,
      saving,
      saveError,
      clearSaveError: () => setSaveError(null),
    }),
    [
      hardware.data,
      hardware.loading,
      hardware.error,
      limits.data,
      limits.loading,
      limits.error,
      reload,
      save,
      saving,
      saveError,
    ],
  );
}
