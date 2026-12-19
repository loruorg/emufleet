/**
 * One ordered queue of input for one device.
 *
 * Steps are sent one at a time, in the order they were made, so typed text
 * cannot arrive after the Enter that follows it. A step that waits behind a
 * slow one is folded into the step before it when the two can be one
 * command: pointer moves keep only the latest point, wheel deltas add up, a
 * held key counts its repeats, and typed text joins. So a fast pointer or a
 * held key costs one command for each round trip, not one for each event.
 */

import type { PointerPhase, TilePoint } from "@/types/stream";

/** The most presses one key step carries (the backend's own limit). */
export const MAX_KEY_REPEAT = 32;

export type InputStep =
  | {
      kind: "pointer";
      phase: PointerPhase;
      at: TilePoint;
      /** One finger of a multi-touch gesture. 0 when not given. */
      finger?: number;
      /** Send the step live to the sync group the device leads. */
      sync?: boolean;
    }
  | { kind: "scroll"; at: TilePoint; dx: number; dy: number }
  | { kind: "key"; key: string; times: number }
  | { kind: "text"; text: string }
  /** A whole tap or swipe, sent after release to a sync group's devices. */
  | { kind: "gesture"; from: TilePoint; to: TilePoint; ms: number };

/** The one step that does the work of `earlier` then `later`, or `null`. */
export function merge(earlier: InputStep, later: InputStep): InputStep | null {
  if (
    earlier.kind === "pointer" &&
    later.kind === "pointer" &&
    earlier.phase === "move" &&
    later.phase === "move" &&
    (earlier.finger ?? 0) === (later.finger ?? 0) &&
    Boolean(earlier.sync) === Boolean(later.sync)
  ) {
    return later;
  }
  if (earlier.kind === "scroll" && later.kind === "scroll") {
    return {
      ...earlier,
      dx: earlier.dx + later.dx,
      dy: earlier.dy + later.dy,
    };
  }
  if (
    earlier.kind === "key" &&
    later.kind === "key" &&
    earlier.key === later.key &&
    earlier.times + later.times <= MAX_KEY_REPEAT
  ) {
    return { ...earlier, times: earlier.times + later.times };
  }
  if (earlier.kind === "text" && later.kind === "text") {
    return { kind: "text", text: earlier.text + later.text };
  }
  return null;
}

/**
 * Fold `step` into the steps that wait, in place. A pointer move replaces the
 * last waiting move of the same finger, also when other fingers' steps are
 * after it, so several held fingers cost one command each per round trip.
 * It never passes a down or up of its own finger. Returns `true` when the
 * step was folded.
 */
export function fold(waiting: InputStep[], step: InputStep): boolean {
  const last = waiting.at(-1);
  const merged = last ? merge(last, step) : null;
  if (merged) {
    waiting[waiting.length - 1] = merged;
    return true;
  }
  if (step.kind !== "pointer" || step.phase !== "move") return false;
  const finger = step.finger ?? 0;
  for (let index = waiting.length - 1; index >= 0; index -= 1) {
    const earlier = waiting[index];
    if (earlier.kind !== "pointer" || (earlier.finger ?? 0) !== finger) {
      continue;
    }
    const folded = merge(earlier, step);
    if (!folded) return false;
    waiting[index] = folded;
    return true;
  }
  return false;
}

export class InputQueue {
  private readonly waiting: InputStep[] = [];
  private running = false;
  private readonly send: (step: InputStep) => Promise<void>;
  private readonly failed: (error: unknown) => void;

  /**
   * `send` delivers one step. When it throws, the steps still waiting are
   * dropped: they belong to a gesture that already failed, and sending them
   * would only repeat the failure.
   */
  constructor(
    send: (step: InputStep) => Promise<void>,
    failed: (error: unknown) => void,
  ) {
    this.send = send;
    this.failed = failed;
  }

  push(step: InputStep) {
    if (!fold(this.waiting, step)) this.waiting.push(step);
    void this.pump();
  }

  /** How many steps wait behind the one being sent. */
  get backlog(): number {
    return this.waiting.length;
  }

  private async pump() {
    if (this.running) return;
    this.running = true;
    try {
      for (let step = this.waiting.shift(); step; step = this.waiting.shift()) {
        try {
          await this.send(step);
        } catch (error) {
          this.waiting.length = 0;
          this.failed(error);
        }
      }
    } finally {
      this.running = false;
    }
  }
}
