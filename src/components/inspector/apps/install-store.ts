"use client";

/**
 * One install, shared by three surfaces.
 *
 * The drop overlay starts an install, the Apps section shows it, and the
 * command palette can start another — so the state cannot live in any of them.
 * It is a module store, exactly like the shell's registries, and every surface
 * reads the same snapshot.
 *
 * The container is unpacked ONCE on the host and shared by every device, so a
 * fleet install of a 300 MB bundle costs one inflate, not thirty.
 */

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useSyncExternalStore } from "react";

import { invalidatePackages } from "@/hooks/use-packages";
import {
  type ApkInspection,
  type DeviceInstallOutcome,
  type FleetInstallReport,
  INSTALL_PROGRESS_EVENT,
  type InstallOptions,
  type InstallProgress,
  type InstallSet,
  type SourcePlan,
} from "@/types/apps";
import type { Device } from "@/types/device";

export const DEFAULT_OPTIONS: InstallOptions = {
  // Gradle stamps `testOnly` on every debug build, and a debug build is what a
  // developer drags onto this window. Off by default, this feature fails on
  // its most common input with INSTALL_FAILED_TEST_ONLY.
  reinstall: true,
  allow_test: true,
  allow_downgrade: false,
  grant_permissions: false,
  abi: null,
};

export interface InstallState {
  /** The APK the user chose, as a host path. */
  path: string;
  /** The other APKs of a loose split set; `path` is the base. */
  parts: string[];
  inspecting: boolean;
  inspection: ApkInspection | null;
  inspectError: string | null;
  options: InstallOptions;
  running: boolean;
  /** Live phase per device id, from `app-install-progress`. */
  progress: Record<string, InstallProgress>;
  /** Device ids this run is aimed at, in order. */
  targets: string[];
  report: FleetInstallReport | null;
  error: string | null;
}

const BLANK: InstallState = {
  path: "",
  parts: [],
  inspecting: false,
  inspection: null,
  inspectError: null,
  options: DEFAULT_OPTIONS,
  running: false,
  progress: {},
  targets: [],
  report: null,
  error: null,
};

let state: InstallState = BLANK;
const listeners = new Set<() => void>();
let unlisten: (() => void) | null = null;

function set(next: Partial<InstallState>) {
  state = { ...state, ...next };
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function useInstall(): InstallState {
  return useSyncExternalStore(
    subscribe,
    () => state,
    () => BLANK,
  );
}

/** A non-reactive read, for a palette command with no component of its own. */
export function readInstall(): InstallState {
  return state;
}

export function setInstallPath(path: string, parts: string[] = []) {
  set({
    path,
    parts,
    inspection: null,
    inspectError: null,
    report: null,
    error: null,
  });
}

export function setInstallOption<K extends keyof InstallOptions>(
  key: K,
  value: InstallOptions[K],
) {
  set({ options: { ...state.options, [key]: value } });
}

export function resetInstall() {
  state = { ...BLANK, options: state.options };
  for (const listener of listeners) listener();
}

/** Read the APK on the host. Never touches a device. */
export async function inspectApk(
  path: string,
  parts: string[] = state.path.trim() === path.trim() ? state.parts : [],
): Promise<ApkInspection | null> {
  const trimmed = path.trim();
  if (trimmed.length === 0) return null;
  set({
    path: trimmed,
    parts,
    inspecting: true,
    inspectError: null,
    inspection: null,
    report: null,
  });
  try {
    const inspection = await invoke<ApkInspection>("inspect_apk", {
      path: trimmed,
    });
    set({ inspecting: false, inspection });
    return inspection;
  } catch (error) {
    set({ inspecting: false, inspectError: String(error) });
    return null;
  }
}

async function wireProgress() {
  if (unlisten) return;
  unlisten = await listen<InstallProgress>(INSTALL_PROGRESS_EVENT, (event) => {
    const payload = event.payload;
    set({ progress: { ...state.progress, [payload.device_id]: payload } });
  });
}

/**
 * Install on one device or on many.
 *
 * A fleet install never fails as a batch: each device is resolved and
 * installed independently, so one device that stopped produces one failed row
 * and the rest still get the app.
 */
export async function runInstall(
  deviceIds: string[],
  path = state.path,
  parts = state.parts,
): Promise<FleetInstallReport | null> {
  const trimmed = path.trim();
  if (trimmed.length === 0 || deviceIds.length === 0) return null;

  await wireProgress();
  set({
    running: true,
    error: null,
    report: null,
    progress: {},
    targets: deviceIds,
    path: trimmed,
    parts,
  });

  try {
    if (deviceIds.length === 1) {
      const outcome = await invoke<DeviceInstallOutcome>("install_apk", {
        id: deviceIds[0],
        path: trimmed,
        options: state.options,
        parts,
      });
      const report: FleetInstallReport = {
        package: outcome.package,
        total: 1,
        succeeded: outcome.success ? 1 : 0,
        failed: outcome.success ? 0 : 1,
        results: [outcome],
        warnings: [],
        duration_ms: outcome.duration_ms,
      };
      landed(report);
      set({ running: false, report });
      return report;
    }

    const report = await invoke<FleetInstallReport>("install_apk_fleet", {
      ids: deviceIds,
      path: trimmed,
      options: state.options,
      parts,
    });
    landed(report);
    set({ running: false, report });
    return report;
  } catch (error) {
    set({ running: false, error: String(error) });
    return null;
  }
}

/** A device that got the app lists it at once, with no manual refresh. */
function landed(report: FleetInstallReport) {
  for (const result of report.results) {
    if (result.success) invalidatePackages(result.device_id);
  }
}

/** Split the files of one drop into install sets, through the backend. */
export function planSources(paths: string[]): Promise<SourcePlan> {
  return invoke<SourcePlan>("plan_install_sources", { paths });
}

/**
 * Install each set of a drop, one after the other. Each set is one app: a
 * bundle, one APK, or a base and its splits. Resolves to the reports in order.
 */
export async function runInstallSets(
  deviceIds: string[],
  sets: InstallSet[],
): Promise<FleetInstallReport[]> {
  const reports: FleetInstallReport[] = [];
  for (const installSet of sets) {
    const [base, ...parts] = installSet.paths;
    if (!base) continue;
    await inspectApk(base, parts);
    const report = await runInstall(deviceIds, base, parts);
    if (report) reports.push(report);
  }
  return reports;
}

/* -------------------------------------------------------------------------
 * Helpers
 * ---------------------------------------------------------------------- */

/**
 * The devices a drop or an install button would act on.
 *
 * The selection first, because that is what the user pointed at. With nothing
 * selected it is every RUNNING device — a fleet tool whose default target is
 * "one device" is not a fleet tool — and the surface always names the count
 * before anything is sent, so it is never a surprise.
 */
export function installTargets(
  devices: Device[],
  selectedIds: string[],
): Device[] {
  const selected = devices.filter(
    (device) => selectedIds.includes(device.id) && device.status === "running",
  );
  if (selected.length > 0) return selected;
  return devices.filter((device) => device.status === "running");
}

const INSTALLABLE = /\.(apk|apks|xapk|apkm|zip)$/i;

/** True when a dropped path is something this feature can install. */
export function looksInstallable(path: string): boolean {
  return INSTALLABLE.test(path);
}

/** The file name of a host path, for a label. */
export function baseName(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}
