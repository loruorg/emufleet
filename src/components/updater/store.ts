"use client";

/**
 * The one updater state of the window, shared by the shell notice and the
 * About rows, and the calls that move it. The backend keeps the update and
 * its downloaded package; this keeps only what the UI shows.
 */

import { Channel, invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";

import {
  afterCheck,
  type FailedStep,
  type UpdaterPhase,
  updateOf,
} from "@/components/updater/model";
import type { DownloadProgress, UpdateInfo } from "@/types/updater";

interface Snapshot {
  state: UpdaterPhase;
  /** The version "Later" hid. */
  dismissedVersion: string | null;
}

let snapshot: Snapshot = { state: { phase: "idle" }, dismissedVersion: null };
let launchChecked = false;
const listeners = new Set<() => void>();

function set(next: Partial<Snapshot>): void {
  snapshot = { ...snapshot, ...next };
  for (const listener of listeners) listener();
}

function fail(step: FailedStep, error: unknown, update: UpdateInfo | null) {
  set({
    state: { phase: "failed", step, error: String(error), update },
  });
}

/** Ask the feed for a newer version. A busy updater ignores the call. */
export async function checkForUpdates(automatic: boolean): Promise<void> {
  const { phase } = snapshot.state;
  if (
    phase === "checking" ||
    phase === "downloading" ||
    phase === "restarting"
  ) {
    return;
  }
  set({ state: { phase: "checking" } });
  try {
    const update = await invoke<UpdateInfo | null>("updater_check", {
      automatic,
    });
    set({ state: afterCheck(update) });
  } catch (error) {
    fail("check", error, null);
  }
}

/** The check at launch, once per window, when the setting allows it. */
export function checkAtLaunch(enabled: boolean): void {
  if (launchChecked || !enabled) return;
  launchChecked = true;
  void checkForUpdates(true);
}

export async function downloadUpdate(): Promise<void> {
  const update = updateOf(snapshot.state);
  if (!update) return;
  set({ state: { phase: "downloading", update, progress: null } });
  const channel = new Channel<DownloadProgress>();
  channel.onmessage = (progress) => {
    if (snapshot.state.phase === "downloading") {
      set({ state: { phase: "downloading", update, progress } });
    }
  };
  try {
    await invoke("updater_download", { onProgress: channel });
    set({ state: { phase: "ready", update } });
  } catch (error) {
    fail("download", error, update);
  }
}

/** Install and restart. The backend asks first when devices are running. */
export async function restartToUpdate(): Promise<void> {
  const update = updateOf(snapshot.state);
  if (!update) return;
  set({ state: { phase: "restarting", update } });
  try {
    const restarting = await invoke<boolean>("updater_restart");
    if (!restarting) set({ state: { phase: "ready", update } });
  } catch (error) {
    fail("restart", error, update);
  }
}

/** Repeat the step that failed. */
export function retryUpdate(): void {
  const { state } = snapshot;
  if (state.phase !== "failed") return;
  if (state.step === "check" || !state.update) {
    void checkForUpdates(false);
  } else if (state.step === "download") {
    void downloadUpdate();
  } else {
    set({ state: { phase: "ready", update: state.update } });
    void restartToUpdate();
  }
}

/** Hide the notice for this version. Settings > About still shows it. */
export function dismissUpdate(): void {
  const update = updateOf(snapshot.state);
  if (update) set({ dismissedVersion: update.version });
}

export function openReleasePage(version?: string): void {
  void invoke("updater_open_release", { version: version ?? null }).catch(
    () => {},
  );
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

const read = () => snapshot;

export function useUpdater(): Snapshot {
  return useSyncExternalStore(subscribe, read, read);
}
