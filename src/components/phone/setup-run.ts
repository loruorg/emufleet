"use client";

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useSyncExternalStore } from "react";

import type { RunEnd, RunView } from "@/components/phone/setup-model";
import { watchDownloads } from "@/hooks/download-store";
import { bootNewDevice } from "@/hooks/new-device";
import type { DefaultBootMode } from "@/hooks/use-settings";
import { isCancellation } from "@/types/sdk";
import {
  AUTO_SETUP_COMMAND,
  type AutoSetupArgs,
  type PlannedPackage,
  SETUP_STAGE_EVENT,
  type SetupFailure,
  type SetupStageEvent,
  type SetupStatus,
  type SetupSummary,
} from "@/types/setup";

/**
 * The setup run, at module scope.
 *
 * It outlives the screen: going back and opening setup again shows the run
 * that is going, not a second "Set up" button. After a window reload it adopts
 * a run the backend still has (`setup_status_cmd`).
 */

export interface SetupRun extends RunView {
  /** `starting`: setup is done and the new device is starting. */
  phase: "idle" | "running" | "cancelling" | "starting" | "ended";
  message: string | null;
  summary: SetupSummary | null;
  /** A device was made but did not start; the reason. */
  startError: string | null;
  /** What stopped a failed run, from the backend's `failed` event. */
  failure: SetupFailure | null;
}

const IDLE: SetupRun = {
  phase: "idle",
  stage: "idle",
  end: null,
  packages: [],
  latched: [],
  message: null,
  summary: null,
  startError: null,
  failure: null,
};

let run: SetupRun = IDLE;
const listeners = new Set<() => void>();
let attached = false;
/** True while this window awaits `auto_setup_cmd`; its result ends the run. */
let owned = false;

function set(patch: Partial<SetupRun>) {
  run = { ...run, ...patch };
  for (const listener of listeners) listener();
}

function onStage(event: SetupStageEvent) {
  if (event.stage === "failed" && event.failure) {
    // Kept even for an owned run: the command's result is only a sentence.
    set({ failure: event.failure });
  }
  if (event.stage === "ready" || event.stage === "failed") {
    // This window ends its own run from the command's result, after the new
    // device starts. An adopted run ends here.
    if (owned || run.phase === "idle") return;
    set({
      phase: "ended",
      end: event.stage,
      message: event.message,
    });
    return;
  }
  set({
    phase: run.phase === "cancelling" ? "cancelling" : "running",
    stage: event.stage,
    message: event.message,
    end: null,
    ...(event.stage === "downloading" ? { packages: event.packages } : {}),
  });
}

function latch(pkg: string) {
  if (!run.packages.some((p: PlannedPackage) => p.path === pkg)) return;
  if (run.latched.includes(pkg)) return;
  set({ latched: [...run.latched, pkg] });
}

function attach() {
  if (attached) return;
  attached = true;
  void listen<SetupStageEvent>(SETUP_STAGE_EVENT, (event) =>
    onStage(event.payload),
  ).catch(() => {
    attached = false;
  });
  watchDownloads((kind, pkg) => {
    if (kind === "finished") latch(pkg);
  });
  void invoke<SetupStatus | null>("setup_status_cmd")
    .then((status) => {
      if (!status?.running || owned || !status.last) return;
      set({ phase: "running" });
      onStage(status.last);
    })
    .catch(() => undefined);
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function useSetupRun(): SetupRun {
  useEffect(attach, []);
  return useSyncExternalStore(
    subscribe,
    () => run,
    () => IDLE,
  );
}

function end(kind: RunEnd, message: string | null) {
  owned = false;
  set({ phase: "ended", end: kind, message });
}

/**
 * Run setup, then start the new device headless with the boot preference.
 * `after` refreshes the shell's SDK and fleet reads.
 */
export async function startSetup(
  image: string | null,
  bootPolicy: DefaultBootMode,
  after: () => Promise<void>,
): Promise<void> {
  if (run.phase === "running" || run.phase === "cancelling" || owned) return;
  owned = true;
  run = { ...IDLE, phase: "running", stage: "checking_host" };
  set({});
  const args: AutoSetupArgs = { acceptLicenses: true, image };
  let summary: SetupSummary;
  try {
    summary = await invoke<SetupSummary>(AUTO_SETUP_COMMAND, { ...args });
  } catch (failure) {
    const cancelled = isCancellation(failure) || run.phase === "cancelling";
    if (!cancelled && !run.failure) {
      // The `failed` event may land after the result; the backend keeps it.
      const status = await invoke<SetupStatus | null>("setup_status_cmd").catch(
        () => null,
      );
      if (status?.last?.failure) set({ failure: status.last.failure });
    }
    end(cancelled ? "cancelled" : "failed", cancelled ? null : String(failure));
    await after().catch(() => undefined);
    return;
  }
  set({ summary });
  await after().catch(() => undefined);
  const id = summary.created_device_id;
  if (id) {
    set({ phase: "starting", stage: "creating_device" });
    try {
      await bootNewDevice(id, bootPolicy);
    } catch (failure) {
      set({ startError: String(failure) });
    }
    await after().catch(() => undefined);
  }
  owned = false;
  set({ phase: "ended", end: "ready", stage: "ready", message: null });
}

export async function cancelSetup(): Promise<void> {
  if (run.phase !== "running") return;
  set({ phase: "cancelling" });
  await invoke<number>("cancel_bootstrap_cmd").catch(() => 0);
}
