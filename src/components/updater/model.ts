/**
 * The update flow as data: pure functions over the updater's phases.
 *
 * Kept free of React and Tauri so `node --test` can run it
 * (`model.test.mjs`). `store.ts` holds the state and calls the backend.
 */

import type { DownloadProgress, UpdateInfo } from "@/types/updater";

/** Which step failed, so the retry repeats that step. */
export type FailedStep = "check" | "download" | "restart";

export type UpdaterPhase =
  | { phase: "idle" }
  | { phase: "checking" }
  | { phase: "current" }
  | { phase: "available"; update: UpdateInfo }
  | {
      phase: "downloading";
      update: UpdateInfo;
      progress: DownloadProgress | null;
    }
  | { phase: "ready"; update: UpdateInfo }
  | { phase: "restarting"; update: UpdateInfo }
  | {
      phase: "failed";
      step: FailedStep;
      error: string;
      update: UpdateInfo | null;
    };

/** The update a phase is about, if any. */
export function updateOf(state: UpdaterPhase): UpdateInfo | null {
  switch (state.phase) {
    case "available":
    case "downloading":
    case "ready":
    case "restarting":
    case "failed":
      return state.update;
    default:
      return null;
  }
}

/** The phase a check's answer leads to. */
export function afterCheck(update: UpdateInfo | null): UpdaterPhase {
  return update ? { phase: "available", update } : { phase: "current" };
}

/** Downloaded share, 0 to 1. `null` while the size is unknown. */
export function fraction(progress: DownloadProgress | null): number | null {
  if (!progress || progress.total === null || progress.total <= 0) return null;
  return Math.min(1, Math.max(0, progress.downloaded / progress.total));
}

/**
 * Whether the shell shows the notice. "Later" hides one version until a
 * newer one appears; a download the user started stays in view.
 */
export function noticeVisible(
  state: UpdaterPhase,
  dismissedVersion: string | null,
): boolean {
  switch (state.phase) {
    case "downloading":
    case "ready":
    case "restarting":
      return true;
    case "available":
      return state.update.version !== dismissedVersion;
    case "failed":
      return (
        state.step !== "check" &&
        state.update !== null &&
        state.update.version !== dismissedVersion
      );
    default:
      return false;
  }
}

/** True when this copy installs the update itself. */
export function installsInPlace(update: UpdateInfo): boolean {
  return update.install.kind === "inPlace";
}
