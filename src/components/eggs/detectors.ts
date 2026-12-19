/**
 * Pure input detectors for the egg triggers. Each takes plain values with a
 * time in milliseconds, so the rules can be tested without a DOM.
 */

export const KONAMI = [
  "arrowup",
  "arrowup",
  "arrowdown",
  "arrowdown",
  "arrowleft",
  "arrowright",
  "arrowleft",
  "arrowright",
  "b",
  "a",
] as const;

/**
 * Matches a fixed key sequence in the most recent keys. A pause longer than
 * `gap` forgets the keys before it.
 */
export class KeySequence {
  private readonly keys: readonly string[];
  private readonly gap: number;
  private recent: string[] = [];
  private last = Number.NEGATIVE_INFINITY;

  constructor(keys: readonly string[], gap = 1500) {
    this.keys = keys;
    this.gap = gap;
  }

  /** Feed one key. True when it completes the sequence. */
  push(key: string, time: number): boolean {
    if (time - this.last > this.gap) this.recent = [];
    this.last = time;
    this.recent = [...this.recent, key.toLowerCase()].slice(-this.keys.length);
    const hit =
      this.recent.length === this.keys.length &&
      this.recent.every((value, index) => value === this.keys[index]);
    if (hit) this.recent = [];
    return hit;
  }
}

/**
 * Counts presses of one key inside a window. True on the `times`th press
 * that falls inside `within` milliseconds of the first.
 */
export class RepeatPress {
  private readonly times: number;
  private readonly within: number;
  private presses: number[] = [];

  constructor(times: number, within: number) {
    this.times = times;
    this.within = within;
  }

  push(time: number): boolean {
    this.presses = [...this.presses, time].filter(
      (at) => time - at <= this.within,
    );
    if (this.presses.length >= this.times) {
      this.presses = [];
      return true;
    }
    return false;
  }

  reset(): void {
    this.presses = [];
  }
}

/**
 * A shake: the pointer or the window reverses direction four times within
 * one second, each leg at least `leg` pixels long. Slow drags and small
 * wobbles never count.
 */
export class ShakeDetector {
  private readonly leg: number;
  private readonly turns: number;
  private readonly within: number;
  private axes = [new Axis(), new Axis()];

  constructor(leg = 24, turns = 4, within = 1000) {
    this.leg = leg;
    this.turns = turns;
    this.within = within;
  }

  /** Feed one position. True when it completes a shake. */
  push(x: number, y: number, time: number): boolean {
    const hit = [x, y].some((value, index) =>
      this.axes[index].push(value, time, this.leg, this.turns, this.within),
    );
    if (hit) this.reset();
    return hit;
  }

  reset(): void {
    this.axes = [new Axis(), new Axis()];
  }
}

class Axis {
  /** The far end of the current leg. */
  private extreme: number | null = null;
  private direction = 0;
  private turns: number[] = [];

  push(
    value: number,
    time: number,
    leg: number,
    count: number,
    within: number,
  ): boolean {
    if (this.extreme === null) {
      this.extreme = value;
      return false;
    }
    const travel = value - this.extreme;
    if (this.direction === 0) {
      if (Math.abs(travel) >= leg) {
        this.direction = Math.sign(travel);
        this.extreme = value;
      }
      return false;
    }
    if (travel * this.direction > 0) {
      this.extreme = value;
      return false;
    }
    if (Math.abs(travel) < leg) return false;
    this.direction = -this.direction;
    this.extreme = value;
    this.turns = [...this.turns, time].filter((at) => time - at <= within);
    return this.turns.length >= count;
  }
}
