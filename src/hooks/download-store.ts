"use client";

import { invoke } from "@tauri-apps/api/core";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { listen } from "@tauri-apps/api/event";
import { useSyncExternalStore } from "react";

import { requestDownloadCancellation } from "@/hooks/download-cancellation";
import {
  applyProgress,
  type DownloadEvent,
  type InstallJob,
  maySweep,
  newJob,
  settle,
  transitions,
} from "@/hooks/download-model";
import { invokeList } from "@/lib/ipc";
import {
  type Interrupted,
  isCancellation,
  isPause,
  PACKAGE_PROGRESS_EVENT,
  type PackageProgress,
  type SdkStatus,
} from "@/types/sdk";

/**
 * Every download in the app, in one place.
 *
 * A download outlives the surface that started it, so the queue lives here,
 * at module scope, attached for the life of the window (the status bar always
 * watches). Downloads from the library, Create, setup and agents all land in
 * the same queue. The backend runs as many at once as the "Downloads at once"
 * preference allows and reports the rest as `queued`.
 *
 * The job model itself is pure and lives in `download-model.ts`.
 */

export type { DownloadEvent, InstallJob } from "@/hooks/download-model";
export {
  applyProgress,
  failedRung,
  isWaiting,
  jobFraction,
  PHASES,
  phaseRungs,
  totalsOf,
  unpackFraction,
} from "@/hooks/download-model";

export type DownloadWatcher = (
  kind: DownloadEvent,
  pkg: string,
  error?: string,
) => void;

/** How long a finished row holds its place once the queue is empty. */
const SETTLED_LINGER_MS = 4000;

interface Snapshot {
  byPackage: Record<string, InstallJob>;
  /** Newest first. Terminal jobs stay until they are dismissed or time out. */
  jobs: InstallJob[];
  /** Jobs still doing work, in the same order. */
  active: InstallJob[];
}

const EMPTY: Snapshot = { byPackage: {}, jobs: [], active: [] };

let snapshot: Snapshot = EMPTY;
const listeners = new Set<() => void>();
const watchers = new Set<DownloadWatcher>();

let unlisten: UnlistenFn | null = null;
let attaching = false;
let adopted = false;
let sweepTimer: number | undefined;

function project(byPackage: Record<string, InstallJob>): Snapshot {
  const jobs = Object.values(byPackage).sort(
    (a, b) => b.startedAt - a.startedAt,
  );
  return { byPackage, jobs, active: jobs.filter((job) => !job.terminal) };
}

function commit(next: Record<string, InstallJob>) {
  const before = snapshot.byPackage;
  snapshot = project(next);
  for (const listener of listeners) listener();
  for (const { kind, job } of transitions(before, next)) {
    for (const watcher of watchers)
      watcher(kind, job.package, job.error ?? undefined);
  }
  scheduleSweep();
}

function update(
  mutate: (prev: Record<string, InstallJob>) => Record<string, InstallJob>,
) {
  commit(mutate(snapshot.byPackage));
}

/**
 * A finished row holds its place while anything else runs, so the batch sum
 * never goes back, then a beat longer. A failed, cancelled or paused one
 * stays until it is dismissed or resumed.
 */
function scheduleSweep() {
  if (sweepTimer !== undefined) return;
  if (!maySweep(snapshot.jobs)) return;
  const due = snapshot.jobs.filter((job) => job.outcome === "done");
  if (due.length === 0) return;
  const newest = Math.max(...due.map((job) => job.updatedAt));
  const wait = Math.max(0, newest + SETTLED_LINGER_MS - Date.now());
  sweepTimer = window.setTimeout(() => {
    sweepTimer = undefined;
    if (!maySweep(snapshot.jobs)) return;
    const next: Record<string, InstallJob> = {};
    for (const [pkg, job] of Object.entries(snapshot.byPackage)) {
      if (job.outcome !== "done") next[pkg] = job;
    }
    commit(next);
  }, wait + 50);
}

/** The managed SDK path, for a resume started by the store itself. */
async function managedSdkPath(): Promise<string | null> {
  const status = await invoke<SdkStatus | null>("sdk_status").catch(() => null);
  return status?.managed_path ?? null;
}

/**
 * Adopt whatever the backend is doing, and continue what a quit stopped.
 *
 * A window reload throws away this store but not the installs, which run in
 * the Rust process. A quit or a crash leaves partial downloads; they continue
 * here, except the ones the user paused, which wait for Resume.
 */
function adoptInFlight() {
  if (adopted) return;
  adopted = true;
  invokeList<string>("installs_in_flight_cmd")
    .then((packages) => {
      if (packages.length === 0) return;
      update((prev) => {
        const next = { ...prev };
        for (const pkg of packages) if (!next[pkg]) next[pkg] = newJob(pkg);
        return next;
      });
    })
    .catch(() => {
      // An unavailable backend is already reported by the catalogue read.
    });
  invokeList<Interrupted>("interrupted_installs_cmd")
    .then(async (stopped) => {
      if (stopped.length === 0) return;
      update((prev) => {
        const next = { ...prev };
        for (const row of stopped) {
          if (!row.paused || next[row.package]) continue;
          next[row.package] = {
            ...settle(undefined, row.package, "paused"),
            phase: "download",
            bytes: row.bytes,
            total: row.total,
          };
        }
        return next;
      });
      const sdkPath = await managedSdkPath();
      for (const row of stopped) {
        if (!row.paused) void startDownload(row.package, sdkPath);
      }
    })
    .catch(() => {
      // Nothing to continue.
    });
}

function attach() {
  if (unlisten || attaching) return;
  attaching = true;
  void listen<PackageProgress>(PACKAGE_PROGRESS_EVENT, (event) => {
    const payload = event.payload;
    update((prev) => ({
      ...prev,
      [payload.package]: applyProgress(prev[payload.package], payload),
    }));
  })
    .then((off) => {
      attaching = false;
      // Nobody is watching any more; do not hold a listener open.
      if (listeners.size === 0) void off();
      else unlisten = off;
    })
    .catch(() => {
      attaching = false;
    });
  adoptInFlight();
}

function detach() {
  if (listeners.size > 0) return;
  if (unlisten) {
    void unlisten();
    unlisten = null;
  }
  if (sweepTimer !== undefined) {
    window.clearTimeout(sweepTimer);
    sweepTimer = undefined;
  }
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  attach();
  return () => {
    listeners.delete(listener);
    detach();
  };
}

/* -------------------------------------------------------------------------
 * Actions
 * ---------------------------------------------------------------------- */

/**
 * Start, restart or resume one package: a system image, the emulator or the
 * platform tools. A resumed download continues from its kept bytes. A package
 * already running is left alone rather than started twice.
 */
export async function startDownload(
  pkg: string,
  sdkPath: string | null,
): Promise<void> {
  if (!sdkPath) return;
  let attempt: number | null = null;
  update((prev) => {
    const running = prev[pkg];
    if (running && !running.terminal) return prev;
    const job = newJob(pkg);
    attempt = job.attempt;
    return { ...prev, [pkg]: job };
  });
  if (attempt === null) return;

  const outcome = await invoke("install_package_cmd", { sdkPath, package: pkg })
    .then(() => ({ kind: "done" as const, error: null }))
    .catch((err: unknown) => ({
      kind: isCancellation(err)
        ? ("cancelled" as const)
        : isPause(err)
          ? ("paused" as const)
          : ("failed" as const),
      error: String(err),
    }));
  // The native terminal event normally settled the job already. This covers a
  // refusal that ended before any event, such as a licence not accepted.
  update((prev) =>
    prev[pkg]?.attempt === attempt && !prev[pkg]?.terminal
      ? {
          ...prev,
          [pkg]: settle(
            prev[pkg],
            pkg,
            outcome.kind,
            outcome.kind === "failed" ? outcome.error : null,
          ),
        }
      : prev,
  );
}

export async function cancelDownload(pkg: string): Promise<void> {
  const job = snapshot.byPackage[pkg];
  // A paused download runs nowhere; cancelling it drops its kept bytes.
  if (job?.outcome === "paused") {
    await invoke("clear_paused_download_cmd", { package: pkg }).catch(
      () => undefined,
    );
    dismissDownload(pkg);
    return;
  }
  await requestDownloadCancellation(pkg, {
    read: (name) => snapshot.byPackage[name],
    write: (name, next) => update((prev) => ({ ...prev, [name]: next })),
    request: (name) => invoke<boolean>("cancel_install_cmd", { package: name }),
  });
}

/** Stop a download and keep its bytes for Resume. */
export async function pauseDownload(pkg: string): Promise<void> {
  const job = snapshot.byPackage[pkg];
  if (!job || job.terminal || job.cancelling) return;
  await invoke<boolean>("pause_install_cmd", { package: pkg }).catch(
    () => false,
  );
}

export async function cancelAllDownloads(): Promise<void> {
  await Promise.all(snapshot.active.map((job) => cancelDownload(job.package)));
}

export function dismissDownload(pkg: string): void {
  update((prev) => {
    if (!(pkg in prev)) return prev;
    const next = { ...prev };
    delete next[pkg];
    return next;
  });
}

/** Watch starts and ends of every install, for toasts and list reloads. */
export function watchDownloads(watcher: DownloadWatcher): () => void {
  watchers.add(watcher);
  return () => {
    watchers.delete(watcher);
  };
}

/** Send the "Downloads at once" preference to the installer. */
export function syncInstallLimit(limit: number): void {
  void invoke<number>("set_install_limit_cmd", { limit }).catch(
    () => undefined,
  );
}

/* -------------------------------------------------------------------------
 * Reading it
 * ---------------------------------------------------------------------- */

/**
 * Every download, live. With nothing running it returns one frozen empty
 * snapshot, so it never churns a component that only cares about downloads.
 */
export function useDownloads(): Snapshot {
  return useSyncExternalStore(
    subscribe,
    () => snapshot,
    () => EMPTY,
  );
}
