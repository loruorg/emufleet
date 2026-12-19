/**
 * Honeycomb: a hex comb grows as a cellular automaton. An empty cell is built
 * with a chance that rises with the number of built neighbours, so the comb
 * spreads from one cell in an uneven front. Each new cell lays its six walls,
 * fills with honey from the bottom, and is capped with wax. A bee works it.
 */

import {
  clamp,
  Grid,
  rng,
  type SceneDef,
  seconds,
  smoothstep,
  stepped,
  TONE,
} from "./kit.ts";

const GENERATION = 0.12;
const WALLS = 0.4;
const FILL_FROM = 0.7;
const FILL_TO = 2.6;
const CAP_AT = 3.6;
/** Chance to build, by count of built neighbours. */
const CHANCE = [0, 0.035, 0.1, 0.3, 0.6, 0.9, 1];

interface Comb {
  n: number;
  qs: number;
  rs: number;
  /** Seconds at which each cell was built, or Infinity. */
  born: Float32Array;
  random: () => number;
}

function size(cols: number): number {
  return clamp(Math.round(cols / 22), 1, 4);
}

function neighbours(q: number, r: number): [number, number][] {
  const odd = q % 2 !== 0;
  return odd
    ? [
        [q, r - 1],
        [q, r + 1],
        [q - 1, r],
        [q - 1, r + 1],
        [q + 1, r],
        [q + 1, r + 1],
      ]
    : [
        [q, r - 1],
        [q, r + 1],
        [q - 1, r - 1],
        [q - 1, r],
        [q + 1, r - 1],
        [q + 1, r],
      ];
}

/** Top-left of hex (q, r) in grid cells. The lattice starts off screen. */
function origin(n: number, q: number, r: number): [number, number] {
  return [(q - 1) * 3 * n, (r - 1) * 2 * n + (q % 2 !== 0 ? n : 0)];
}

export const honeycomb: SceneDef = {
  duration: 10_000,
  still: 8600,
  create(seed) {
    const comb = stepped<Comb>(
      (cols, rows) => {
        const n = size(cols);
        const qs = Math.ceil(cols / (3 * n)) + 2;
        const rs = Math.ceil(rows / (2 * n)) + 2;
        const born = new Float32Array(qs * rs).fill(Number.POSITIVE_INFINITY);
        // The first cell, in the middle.
        const q = Math.floor(qs / 2);
        const r = Math.floor(rs / 2);
        born[r * qs + q] = 0.2;
        return { n, qs, rs, born, random: rng(seed) };
      },
      (state, time) => {
        const { qs, rs, born, random } = state;
        const births: number[] = [];
        for (let r = 0; r < rs; r += 1) {
          for (let q = 0; q < qs; q += 1) {
            if (born[r * qs + q] !== Number.POSITIVE_INFINITY) continue;
            let built = 0;
            for (const [nq, nr] of neighbours(q, r)) {
              if (nq < 0 || nr < 0 || nq >= qs || nr >= rs) continue;
              if (born[nr * qs + nq] <= time) built += 1;
            }
            if (random() < CHANCE[built]) births.push(r * qs + q);
          }
        }
        for (const at of births) born[at] = time + GENERATION;
      },
      GENERATION,
    );

    return (ms, cols, rows) => {
      const grid = new Grid(cols, rows);
      const t = seconds(ms);
      if (grid.cols === 0 || grid.rows === 0) return grid.frame();
      const state = comb(t, grid.cols, grid.rows);
      const { n, qs, rs, born } = state;

      for (let r = 0; r < rs; r += 1) {
        for (let q = 0; q < qs; q += 1) {
          const age = t - born[r * qs + q];
          if (!(age >= 0)) continue;
          const [ox, oy] = origin(n, q, r);
          const span = 2 * n - 1;

          // Honey rises from the floor of the cell, then a wax cap closes it.
          const level = smoothstep(FILL_FROM, FILL_TO, age) * span;
          // Some cells stay open, so the honey still shows at the end.
          const caps = (q * 31 + r * 17 + seed) % 5 < 3;
          const capped = caps ? smoothstep(CAP_AT, CAP_AT + 0.6, age) : 0;
          for (let j = 1; j <= span; j += 1) {
            const left = j <= n ? n + 1 - j : j - n;
            const right = j <= n ? 3 * n + j : 4 * n + 1 - (j - n);
            const depth = span - j + 1;
            for (let i = left + 1; i < right; i += 1) {
              const x = ox + i;
              const y = oy + j;
              const across = Math.abs(i - 2 * n - 0.5) / (2 * n);
              if (capped > 0 && across < capped) {
                const middle = j === n && i === 2 * n;
                grid.set(
                  x,
                  y,
                  middle ? "o" : ".",
                  middle ? TONE.muted : TONE.faint,
                );
              } else if (depth <= Math.floor(level)) {
                const bubble = (i * 7 + j * 13 + q * 5 + r * 3) % 11 === 0;
                grid.set(
                  x,
                  y,
                  bubble ? "o" : "=",
                  bubble ? TONE.ink : TONE.muted,
                );
              } else if (depth === Math.floor(level) + 1 && level % 1 > 0.2) {
                const wave = Math.sin(i * 1.3 + t * 5) > 0;
                grid.set(x, y, wave ? "~" : "-", TONE.ink);
              }
            }
          }

          // The six walls, laid one after another.
          const walls = Math.ceil(clamp(age / WALLS) * 6);
          const tone = age < 0.6 ? TONE.signal : TONE.ink;
          for (let k = 1; k <= n; k += 1) {
            if (walls > 1) grid.set(ox + 3 * n + k, oy + k, "\\", tone);
            if (walls > 2) grid.set(ox + 4 * n + 1 - k, oy + n + k, "/", tone);
            if (walls > 4) grid.set(ox + k, oy + n + k, "\\", tone);
            if (walls > 5) grid.set(ox + n + 1 - k, oy + k, "/", tone);
          }
          for (let i = n + 1; i <= 3 * n; i += 1) {
            if (walls > 0) grid.set(ox + i, oy, "_", tone);
            if (walls > 3) grid.set(ox + i, oy + 2 * n, "_", tone);
          }
        }
      }

      // A bee works the comb, leaving a dotted flight path.
      const bee = (time: number): [number, number] => [
        grid.cols / 2 + grid.cols * 0.36 * Math.sin(time * 0.83 + 0.4),
        grid.rows / 2 + grid.rows * 0.34 * Math.sin(time * 1.21 + 1.3),
      ];
      if (t > 0.6) {
        for (let k = 1; k <= 8; k += 1) {
          const [px, py] = bee(t - k * 0.06);
          if (k % 2 === 0) grid.set(px, py, ".", TONE.faint);
        }
        const [bx, by] = bee(t);
        const up = Math.floor(t / 0.07) % 2 === 0;
        grid.set(bx - 1, by, up ? "\\" : "-", TONE.ink);
        grid.set(bx, by, "8", TONE.signal);
        grid.set(bx + 1, by, up ? "/" : "-", TONE.ink);
      }
      return grid.frame();
    };
  },
};
