/**
 * The setup run's numbers, derived from the run and the download jobs.
 *
 * Pure, so `node --test` runs it (`setup-model.test.mjs`). A package that
 * finished stays counted after the download store drops its row.
 */

import type { InstallJob } from "@/hooks/download-model";
import type { PlannedPackage, SetupStage } from "@/types/setup";

/** How a run ended, when it ended. */
export type RunEnd = "ready" | "failed" | "cancelled";

export interface RunView {
  /** The last stage the backend announced before the run ended. */
  stage: SetupStage | "idle";
  end: RunEnd | null;
  packages: PlannedPackage[];
  /** Packages seen done in this run, kept after the store drops their rows. */
  latched: readonly string[];
}

type Jobs = Readonly<Record<string, InstallJob | undefined>>;

/** True when a package of this run is installed. Latched: it stays true. */
export function packageDone(view: RunView, jobs: Jobs, path: string): boolean {
  return view.latched.includes(path) || jobs[path]?.outcome === "done";
}

/** Bytes this run downloads, from the plan; null before the plan is known. */
export function plannedBytes(
  packages: readonly PlannedPackage[],
): number | null {
  if (packages.length === 0) return null;
  return packages.reduce((sum, pkg) => sum + pkg.size, 0);
}

/** The whole run's download, for the one progress readout. */
export interface RunProgress {
  bytes: number;
  total: number;
  /** 0..1 over the planned bytes; unpacking counts as the last share. */
  fraction: number;
  /** Bytes per second across the packages downloading now. */
  rate: number | null;
  /** Milliseconds left at `rate`. */
  eta: number | null;
  /** True while only unpacking or checking is left. */
  finishing: boolean;
}

/**
 * Bytes done over the planned bytes. A finished package counts in full; a
 * package that unpacks counts its archive as done. `null` before the plan.
 */
export function runProgress(view: RunView, jobs: Jobs): RunProgress | null {
  const total = plannedBytes(view.packages);
  if (total === null || total === 0) return null;
  let bytes = 0;
  let rate: number | null = null;
  let downloading = false;
  for (const pkg of view.packages) {
    const job = jobs[pkg.path];
    if (packageDone(view, jobs, pkg.path)) {
      bytes += pkg.size;
      continue;
    }
    if (!job) continue;
    if (job.phase === "extract" || job.phase === "verify") {
      bytes += pkg.size;
      continue;
    }
    bytes += Math.min(pkg.size, job.bytes ?? 0);
    if (job.phase === "download") {
      downloading = true;
      if (job.rate !== null) rate = (rate ?? 0) + job.rate;
    }
  }
  const left = Math.max(0, total - bytes);
  return {
    bytes,
    total,
    fraction: Math.min(1, bytes / total),
    rate,
    eta: rate && rate > 0 ? (left / rate) * 1000 : null,
    finishing: !downloading && left === 0,
  };
}
