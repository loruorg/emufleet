/**
 * The shared kit of the ASCII scenes: a character grid with one tone per cell,
 * seeded randomness, easing, and a fixed-step clock for simulations.
 *
 * A scene is a pure function of time and grid size for a given seed. It has no
 * DOM and no imports beyond this kit, so `node --test` can run every frame.
 */

/**
 * A cell is twice as tall as it is wide. Geometry that must stay round
 * multiplies row distances by this before it measures them.
 */
export const CELL_ASPECT = 2;

/** Tone of a cell, quietest to loudest. The renderer maps each to a token. */
export const TONE = {
  none: 0,
  dim: 1,
  faint: 2,
  muted: 3,
  ink: 4,
  signal: 5,
} as const;

export interface Frame {
  cols: number;
  rows: number;
  /** `rows` lines of exactly `cols` characters, joined by `\n`. */
  text: string;
  /** One tone per cell, row by row. */
  tone: Uint8Array;
}

/** Time in milliseconds since the scene started, and the grid size. */
export type SceneFn = (t: number, cols: number, rows: number) => Frame;

export interface SceneDef {
  /** How long the scene plays before the overlay closes, in milliseconds. */
  duration: number;
  /** The moment shown as the one still frame under reduced motion. */
  still: number;
  create: (seed: number) => SceneFn;
}

/** A grid dimension: a whole number, at least zero. */
export function cells(value: number): number {
  return Number.isFinite(value) && value > 0 ? Math.floor(value) : 0;
}

/** A scene time in seconds. Negative or missing time is the first frame. */
export function seconds(ms: number): number {
  return Number.isFinite(ms) && ms > 0 ? ms / 1000 : 0;
}

const SPACE = 32;

export class Grid {
  readonly cols: number;
  readonly rows: number;
  readonly codes: Uint16Array;
  readonly tone: Uint8Array;

  constructor(cols: number, rows: number) {
    this.cols = cells(cols);
    this.rows = cells(rows);
    this.codes = new Uint16Array(this.cols * this.rows).fill(SPACE);
    this.tone = new Uint8Array(this.cols * this.rows);
  }

  inside(x: number, y: number): boolean {
    return x >= 0 && y >= 0 && x < this.cols && y < this.rows;
  }

  /** Put one character. Positions round down; anything off the grid is ignored. */
  set(x: number, y: number, char: string, tone: number): void {
    const cx = Math.floor(x);
    const cy = Math.floor(y);
    if (!this.inside(cx, cy)) return;
    const at = cy * this.cols + cx;
    this.codes[at] = char.charCodeAt(0) || SPACE;
    this.tone[at] = char === " " ? 0 : tone;
  }

  char(x: number, y: number): string {
    if (!this.inside(x, y)) return " ";
    return String.fromCharCode(this.codes[y * this.cols + x]);
  }

  toneAt(x: number, y: number): number {
    if (!this.inside(x, y)) return 0;
    return this.tone[y * this.cols + x];
  }

  /** Write a line of text from `x`, clipped to the grid. */
  write(x: number, y: number, text: string, tone: number): void {
    for (let i = 0; i < text.length; i += 1) {
      if (text[i] !== " ") this.set(x + i, y, text[i], tone);
    }
  }

  frame(): Frame {
    const lines: string[] = [];
    for (let y = 0; y < this.rows; y += 1) {
      const row = this.codes.subarray(y * this.cols, (y + 1) * this.cols);
      let line = "";
      for (let x = 0; x < row.length; x += 512) {
        line += String.fromCharCode(...row.subarray(x, x + 512));
      }
      lines.push(line);
    }
    return {
      cols: this.cols,
      rows: this.rows,
      text: lines.join("\n"),
      tone: this.tone,
    };
  }
}

/** A small seeded generator. Same seed, same sequence, in every runtime. */
export function rng(seed: number): () => number {
  let state = (Math.floor(seed) ^ 0x9e3779b9) >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let value = state;
    value = Math.imul(value ^ (value >>> 15), value | 1);
    value ^= value + Math.imul(value ^ (value >>> 7), value | 61);
    return ((value ^ (value >>> 14)) >>> 0) / 4294967296;
  };
}

/** A stable value in [0, 1) for a tuple of integers. */
export function hash(a: number, b = 0, c = 0): number {
  let value = Math.imul(Math.floor(a) | 0, 0x27d4eb2d);
  value ^= Math.imul(Math.floor(b) | 0, 0x165667b1);
  value ^= Math.imul(Math.floor(c) | 0, 0x9e3779b1);
  value = Math.imul(value ^ (value >>> 15), 0x85ebca6b);
  value = Math.imul(value ^ (value >>> 13), 0xc2b2ae35);
  return ((value ^ (value >>> 16)) >>> 0) / 4294967296;
}

export function clamp(value: number, low = 0, high = 1): number {
  return Math.min(high, Math.max(low, value));
}

export function lerp(from: number, to: number, amount: number): number {
  return from + (to - from) * amount;
}

/** 0 before `edge0`, 1 after `edge1`, smooth between. */
export function smoothstep(edge0: number, edge1: number, x: number): number {
  const t = clamp((x - edge0) / (edge1 - edge0));
  return t * t * (3 - 2 * t);
}

export function easeOutCubic(t: number): number {
  const u = 1 - clamp(t);
  return 1 - u * u * u;
}

export function easeInOutCubic(t: number): number {
  const u = clamp(t);
  return u < 0.5 ? 4 * u * u * u : 1 - (-2 * u + 2) ** 3 / 2;
}

/** An ease-out that overshoots once and settles, for a snap or a landing. */
export function easeOutBack(t: number, overshoot = 1.6): number {
  const u = clamp(t) - 1;
  return 1 + (overshoot + 1) * u * u * u + overshoot * u * u;
}

/** Luminance ramp, darkest first. */
export const RAMP = " .:-=+*#%@";

/** The ramp character for a luminance in [0, 1]. */
export function shade(luminance: number): string {
  const at = Math.round(clamp(luminance) * (RAMP.length - 1));
  return RAMP[at];
}

/** The tone that carries a luminance in [0, 1]. */
export function toneOf(luminance: number): number {
  if (luminance > 0.86) return TONE.signal;
  if (luminance > 0.6) return TONE.ink;
  if (luminance > 0.36) return TONE.muted;
  if (luminance > 0.16) return TONE.faint;
  return TONE.dim;
}

/** Shade a cell from a luminance: ramp character and matching tone. */
export function plot(grid: Grid, x: number, y: number, luminance: number) {
  const char = shade(luminance);
  if (char !== " ") grid.set(x, y, char, toneOf(luminance));
}

/**
 * A fixed-step clock for a simulation. The state is rebuilt from the seed when
 * the grid changes size or time runs backwards, then stepped forward in equal
 * steps, so the same seed and the same time always give the same state however
 * often frames are drawn.
 */
export function stepped<State>(
  init: (cols: number, rows: number) => State,
  step: (state: State, time: number, dt: number) => void,
  dt = 1 / 30,
): (t: number, cols: number, rows: number) => State {
  let state: State | null = null;
  let size = "";
  let now = 0;
  return (t, cols, rows) => {
    const target = t;
    const key = `${cols}x${rows}`;
    if (state === null || key !== size || target < now - 1e-9) {
      state = init(cols, rows);
      size = key;
      now = 0;
    }
    while (now + dt <= target + 1e-9) {
      step(state, now, dt);
      now += dt;
    }
    return state;
  };
}

/** A straight line of characters, the character picked from its slope. */
export function line(
  grid: Grid,
  x0: number,
  y0: number,
  x1: number,
  y1: number,
  tone: number,
): void {
  const dx = x1 - x0;
  const dy = (y1 - y0) * CELL_ASPECT;
  const angle = Math.atan2(dy, dx);
  const slope = Math.abs(Math.sin(2 * angle)) > 0.7;
  const steep = Math.abs(dy) > Math.abs(dx);
  const char = slope ? (dx * dy > 0 ? "\\" : "/") : steep ? "|" : "-";
  const steps = Math.max(Math.abs(x1 - x0), Math.abs(y1 - y0), 1) * 2;
  for (let i = 0; i <= steps; i += 1) {
    const at = i / steps;
    grid.set(lerp(x0, x1, at), lerp(y0, y1, at), char, tone);
  }
}
