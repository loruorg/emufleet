/**
 * The numbers of an apps setup, from the state that the backend sends.
 *
 * Pure, so `node --test` runs it (`apps-progress.test.mjs`).
 */

import type { CompatSetup, CompatSetupStage } from "@/types/compat";

type Running = Extract<CompatSetup, { state: "running" }>;

/** Where each part starts and ends on the one bar. The download is the wait. */
const SHARE: Record<CompatSetupStage, readonly [number, number]> = {
  program: [0, 0.04],
  download: [0.04, 0.9],
  verify: [0.9, 0.93],
  unpack: [0.93, 0.99],
  prepare: [0.99, 1],
};

/** 0..1 over the whole setup. It never goes back between two parts. */
export function setupFraction(setup: Running): number {
  const [from, to] = SHARE[setup.stage];
  const part = setup.total > 0 ? setup.done / setup.total : 0;
  return from + (to - from) * Math.min(1, Math.max(0, part));
}

/** Milliseconds left of a download; null when it cannot be told. */
export function setupTimeLeft(setup: Running): number | null {
  if (setup.stage !== "download" || !setup.rate || setup.total <= 0)
    return null;
  return (Math.max(0, setup.total - setup.done) / setup.rate) * 1000;
}
