/**
 * The download job model: pure functions over `package-progress` events.
 *
 * Kept free of React and Tauri so `node --test` can run it
 * (`download-model.test.mjs`). The store in `download-store.ts` holds the
 * jobs and calls these.
 */

import type { InstallPhase, PackageProgress } from "@/types/sdk";

/** Phase order, which is also the four rungs of the install ladder. */
export const PHASES: readonly InstallPhase[] = [
  "download",
  "verify",
  "extract",
  "done",
] as const;

/**
 * A job's phase and its outcome are two different facts.
 *
 * `phase` is the last thing the installer reported, so the ladder keeps showing
 * how far the work got. `outcome` is how it ended. Collapsing them loses the
 * one thing a failure has to say: WHERE it broke.
 */
export type JobOutcome = "running" | "done" | "cancelled" | "failed" | "paused";

export interface InstallJob {
  package: string;
  /** Identifies this run, including retries of the same package. */
  attempt: number;
  phase: InstallPhase;
  outcome: JobOutcome;
  /** Archive bytes on disk. */
  bytes: number | null;
  /** Archive size. */
  total: number | null;
  /** Bytes unpacked, while the archive unpacks. */
  unpacked: number | null;
  unpackTotal: number | null;
  message: string;
  /** Bytes per second of the current phase, smoothed. `null` until measured. */
  rate: number | null;
  /** Milliseconds remaining in the current phase, or `null` when unknown. */
  eta: number | null;
  /** The largest download rate seen for this job, so the trace has a scale. */
  peakRate: number;
  startedAt: number;
  updatedAt: number;
  error: string | null;
  /** True once the job can no longer change. */
  terminal: boolean;
  /** Requested locally; the native outcome remains authoritative. */
  cancelling: boolean;
  cancelError: string | null;
}

let nextAttempt = 0;

/**
 * A job that has been accepted but has not reported anything yet.
 *
 * It starts in `queued` rather than `download`, because that is the truth: the
 * backend may hold it behind another install.
 */
export function newJob(pkg: string, now: number = Date.now()): InstallJob {
  nextAttempt += 1;
  return {
    package: pkg,
    attempt: nextAttempt,
    phase: "queued",
    outcome: "running",
    bytes: null,
    total: null,
    unpacked: null,
    unpackTotal: null,
    message: "",
    rate: null,
    eta: null,
    peakRate: 0,
    startedAt: now,
    updatedAt: now,
    error: null,
    terminal: false,
    cancelling: false,
    cancelError: null,
  };
}

/** Settle a job into a terminal outcome without losing where it got to. */
export function settle(
  previous: InstallJob | undefined,
  pkg: string,
  outcome: Exclude<JobOutcome, "running">,
  error: string | null = null,
  now: number = Date.now(),
): InstallJob {
  if (previous?.terminal) return previous;
  const base = previous ?? newJob(pkg, now);
  return {
    ...base,
    phase: outcome === "done" ? "done" : base.phase,
    outcome,
    error,
    rate: null,
    eta: null,
    terminal: true,
    cancelling: false,
    cancelError: null,
    updatedAt: now,
  };
}

const TERMINAL: Partial<Record<InstallPhase, Exclude<JobOutcome, "running">>> =
  {
    done: "done",
    cancelled: "cancelled",
    failed: "failed",
    paused: "paused",
  };

/** Smooth a rate over real arrival times. The first sample gives no rate. */
function nextRate(
  rate: number | null,
  before: number | null,
  after: number | null,
  seconds: number,
): number | null {
  if (before === null || after === null || seconds <= 0.05) return rate;
  const delta = after - before;
  if (delta <= 0) return rate;
  const instant = delta / seconds;
  return rate === null ? instant : rate * 0.7 + instant * 0.3;
}

/**
 * Fold one `package-progress` event into a job.
 *
 * A finished job that hears a new non-terminal event is a new run of the same
 * package: a retry, a resume, or a setup started again. It starts a fresh job
 * rather than being ignored, or a retry would show no bytes at all.
 */
export function applyProgress(
  previous: InstallJob | undefined,
  event: PackageProgress,
  now: number = Date.now(),
): InstallJob {
  const ends = TERMINAL[event.phase];
  if (previous?.terminal && ends) return previous;
  const base =
    previous && !previous.terminal ? previous : newJob(event.package, now);

  // A failure keeps the phase it broke ON: the ladder's whole job is to show
  // WHERE it stopped.
  if (event.phase === "failed") {
    return {
      ...base,
      outcome: "failed",
      error: event.message || base.error,
      rate: null,
      eta: null,
      terminal: true,
      cancelling: false,
      cancelError: null,
      updatedAt: now,
    };
  }

  const seconds = (now - base.updatedAt) / 1000;
  const unpacking = event.phase === "extract";
  let { bytes, total, unpacked, unpackTotal } = base;
  let rate: number | null = null;
  if (event.phase === "download" || event.phase === "paused") {
    if (event.phase === "download") {
      rate = nextRate(
        base.phase === "download" ? base.rate : null,
        base.bytes,
        event.bytes,
        seconds,
      );
    }
    bytes = event.bytes ?? bytes;
    total = event.total ?? total;
  } else if (unpacking) {
    rate = nextRate(
      base.phase === "extract" ? base.rate : null,
      base.unpacked,
      event.bytes,
      seconds,
    );
    unpacked = event.bytes ?? unpacked;
    unpackTotal = event.total ?? unpackTotal;
  }

  const left =
    unpacking && unpacked !== null && unpackTotal !== null
      ? unpackTotal - unpacked
      : !unpacking && bytes !== null && total !== null
        ? total - bytes
        : null;
  const eta =
    rate !== null && rate > 0 && left !== null
      ? Math.max(0, (left / rate) * 1000)
      : null;

  return {
    ...base,
    phase: ends === "paused" ? base.phase : event.phase,
    outcome: ends ?? base.outcome,
    bytes,
    total,
    unpacked,
    unpackTotal,
    message: event.message,
    rate: ends ? null : rate,
    eta: ends ? null : eta,
    peakRate:
      event.phase === "download"
        ? Math.max(base.peakRate, rate ?? 0)
        : base.peakRate,
    updatedAt: now,
    terminal: Boolean(ends),
    cancelling: ends ? false : base.cancelling,
    cancelError: ends ? null : base.cancelError,
  };
}

/** How far through the four phases a job is. `-1` before anything started. */
function phaseIndex(phase: InstallPhase): number {
  if (phase === "queued") return -1;
  if (phase === "cancelled" || phase === "paused") return 0;
  return PHASES.indexOf(phase);
}

/** Which ladder rungs are lit: the phases this job has finished or entered. */
export function phaseRungs(job: InstallJob): boolean[] {
  const at = phaseIndex(job.phase);
  return PHASES.map((_, index) => index <= at);
}

/** The rung a failure happened on, so the ladder can mark it. `-1` when fine. */
export function failedRung(job: InstallJob): number {
  if (job.outcome !== "failed") return -1;
  return Math.max(0, phaseIndex(job.phase));
}

/** Fraction of the archive transferred, or `null` while the size is unknown. */
export function jobFraction(job: InstallJob): number | null {
  if (job.outcome === "done") return 1;
  if (job.bytes === null || job.total === null || job.total <= 0) return null;
  return Math.min(1, job.bytes / job.total);
}

/** Fraction of the archive unpacked, or `null` before unpacking reports. */
export function unpackFraction(job: InstallJob): number | null {
  if (job.outcome === "done") return 1;
  if (job.unpacked === null || !job.unpackTotal) return null;
  return Math.min(1, job.unpacked / job.unpackTotal);
}

/** True while a job is waiting on a backend install slot rather than moving. */
export function isWaiting(job: InstallJob): boolean {
  return !job.terminal && job.phase === "queued";
}

/* -------------------------------------------------------------------------
 * The aggregate
 * ---------------------------------------------------------------------- */

export interface DownloadTotals {
  /** Jobs neither finished nor failed: downloading, unpacking, or queued. */
  active: InstallJob[];
  /** Of those, the ones waiting on a backend install slot. */
  waiting: number;
  bytes: number;
  /** Sum of the known archive sizes; `null` when no job has reported one. */
  total: number | null;
  /** 0…1 across the batch, or `null` while no size is known. */
  fraction: number | null;
  /** Combined transfer rate, or `null` before any job has measured one. */
  rate: number | null;
  /** Time left for the whole batch, or `null` when it cannot be known. */
  eta: number | null;
  /** True when at least one job has broken. */
  failed: boolean;
}

/**
 * The jobs of the current batch: everything still running, and what finished
 * while it ran. A finished job stays in the sum until the queue is empty, so
 * the byte count never goes back when one package ends.
 */
export function batchOf(jobs: InstallJob[]): InstallJob[] {
  if (!jobs.some((job) => !job.terminal)) return [];
  return jobs.filter((job) => !job.terminal || job.outcome === "done");
}

/**
 * The whole batch as one reading, for the status bar and setup.
 *
 * A job whose size the manifest has not reported yet counts but adds nothing
 * to the fraction, so the percentage never jumps back when a late total
 * arrives.
 */
export function totalsOf(jobs: InstallJob[]): DownloadTotals {
  const active = jobs.filter((job) => !job.terminal);
  let bytes = 0;
  let total = 0;
  let sized = 0;
  let rate: number | null = null;
  let eta: number | null = null;
  for (const job of batchOf(jobs)) {
    if (job.total !== null && job.total > 0) {
      total += job.total;
      bytes += job.outcome === "done" ? job.total : (job.bytes ?? 0);
      sized += 1;
    }
    if (job.rate !== null && job.phase === "download")
      rate = (rate ?? 0) + job.rate;
    if (job.eta !== null) eta = Math.max(eta ?? 0, job.eta);
  }
  return {
    active,
    waiting: active.filter(isWaiting).length,
    bytes,
    total: sized > 0 ? total : null,
    fraction: sized > 0 && total > 0 ? Math.min(1, bytes / total) : null,
    rate,
    eta,
    failed: jobs.some((job) => job.outcome === "failed"),
  };
}

/* -------------------------------------------------------------------------
 * Transitions, for announcements and list reloads
 * ---------------------------------------------------------------------- */

export type DownloadEvent =
  "started" | "finished" | "failed" | "cancelled" | "paused";

const ENDED: Record<Exclude<JobOutcome, "running">, DownloadEvent> = {
  done: "finished",
  failed: "failed",
  cancelled: "cancelled",
  paused: "paused",
};

/**
 * What changed between two snapshots: a job that started, and a job that
 * ended. Every install reports here, whoever started it: this window, setup,
 * or an agent through the local API.
 */
export function transitions(
  before: Record<string, InstallJob>,
  after: Record<string, InstallJob>,
): Array<{ kind: DownloadEvent; job: InstallJob }> {
  const out: Array<{ kind: DownloadEvent; job: InstallJob }> = [];
  for (const [pkg, job] of Object.entries(after)) {
    const old = before[pkg];
    const sameRun = old?.attempt === job.attempt;
    if (!job.terminal && !sameRun) out.push({ kind: "started", job });
    if (
      job.terminal &&
      job.outcome !== "running" &&
      !(sameRun && old?.terminal)
    )
      out.push({ kind: ENDED[job.outcome], job });
  }
  return out;
}

/** True when the sweep may drop finished rows: nothing else is running. */
export function maySweep(jobs: InstallJob[]): boolean {
  return !jobs.some((job) => !job.terminal);
}
