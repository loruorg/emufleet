/**
 * Hardware bounds for a device that does not exist yet.
 *
 * `device_hardware_limits` needs a device id, so before creation the bands are
 * mirrored from `src-tauri/src/avd/limits.rs` (`min_ram_mb`, `max_ram_mb`,
 * `MIN_CORES`/`MAX_CORES`) and `avd/disk.rs` (`MIN_DATA_PARTITION_BYTES`).
 * After creation the backend's own limits clamp the values again, so a drift
 * here can only make a choice look different, never write a bad value.
 */

import type { FormFactor } from "@/components/create/facets";

/** `fingerprint::hardware::resolve` writes `hw.cpu.ncore=8` for every preset. */
export const DEFAULT_CORES = 8;
/** `limits::MIN_CORES` and `MAX_CORES`: `-cores` accepts 1..=64. */
export const MIN_CORES = 1;
export const MAX_CORES = 64;

/** `avd_manager` writes `disk.dataPartition.size=6442450944`, the emulator floor. */
export const DEFAULT_STORAGE_GB = 6;
export const STORAGE_CHOICES_GB: readonly number[] = [6, 8, 16, 32, 64];
const GIB = 1024 ** 3;

/** `RAM_CAP_32BIT_MB`: the emulator's ceiling when the guest is 32-bit. */
const RAM_CAP_32BIT_MB = 4096;
/** `RAM_CEILING_MB`: EmuFleet's own guard for a 64-bit guest. */
const RAM_CEILING_MB = 65_536;
/** The largest step offered here. Larger values stay reachable on the device screen. */
const RAM_STEP_CAP_MB = 16_384;
const RAM_STEPS_MB: readonly number[] = [
  1024, 1536, 2048, 2560, 3072, 4096, 6144, 8192, 12_288, 16_384,
];

/** `limits::min_ram_mb` for a 64-bit host, which is every host the emulator ships for. */
export function ramFloorMb(api: number | null, form: FormFactor): number {
  if (api === null) return 0;
  let floor = 0;
  if (api >= 34) floor = Math.max(floor, 2560);
  if (api >= 33 && (form === "tablet" || form === "foldable")) {
    floor = Math.max(floor, 3072);
  }
  if (api >= 29) floor = Math.max(floor, 2048);
  if (api >= 26) floor = Math.max(floor, 1536);
  if (api >= 21) floor = Math.max(floor, 1024);
  return floor;
}

/**
 * `limits::ram_bounds_mb`: 4 GB for a 32-bit guest, otherwise EmuFleet's
 * guard, and never more than this computer gives one device
 * (`host_limits_cmd`). Never below the floor.
 */
export function ramCeilingMb(
  abi: string | null,
  hostMaxMb: number | null = null,
  floor = 0,
): number {
  const emulator =
    abi === "x86" || abi === "armeabi-v7a" ? RAM_CAP_32BIT_MB : RAM_CEILING_MB;
  return Math.max(floor, Math.min(emulator, hostMaxMb ?? emulator));
}

export function clamp(value: number, min: number, max: number): number {
  return Math.min(Math.max(value, min), Math.max(min, max));
}

/** The RAM steps between the floor and the ceiling, with the preset's own value kept. */
export function ramChoices(
  floor: number,
  ceiling: number,
  presetMb: number,
): number[] {
  const top = Math.min(ceiling, Math.max(RAM_STEP_CAP_MB, presetMb));
  const set = new Set<number>();
  for (const step of RAM_STEPS_MB) {
    if (step >= floor && step <= top) set.add(step);
  }
  set.add(clamp(presetMb, floor, ceiling));
  if (set.size === 0) set.add(floor);
  return [...set].sort((a, b) => a - b);
}

/** Threads on this host as the webview reports them, or null when it does not. */
export function hostThreads(): number | null {
  return typeof navigator !== "undefined" && navigator.hardwareConcurrency > 0
    ? navigator.hardwareConcurrency
    : null;
}

/**
 * The ceiling for `-cores`: what the backend says this computer allows
 * (`host_limits_cmd`), else the threads the webview reports.
 */
export function coresCeiling(hostMax: number | null = null): number {
  return clamp(hostMax ?? hostThreads() ?? MAX_CORES, MIN_CORES, MAX_CORES);
}

export function storageBytes(gb: number): number {
  return gb * GIB;
}

/** The next or previous value in a sorted list of choices. */
export function stepThrough(
  choices: readonly number[],
  value: number,
  direction: 1 | -1,
): number {
  if (choices.length === 0) return value;
  if (direction > 0) {
    return choices.find((choice) => choice > value) ?? value;
  }
  for (let index = choices.length - 1; index >= 0; index -= 1) {
    if (choices[index] < value) return choices[index];
  }
  return value;
}

/** `8 GB`, `2.5 GB`. */
export function gbLabel(megabytes: number): string {
  const gb = megabytes / 1024;
  return Number.isInteger(gb) ? `${gb}` : gb.toFixed(1);
}
