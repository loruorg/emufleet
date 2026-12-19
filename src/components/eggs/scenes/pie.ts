/**
 * Pie: a lattice pie on a plate, seen from above at an angle, is eaten one
 * slice at a time. Each slice lifts out, is bitten from the tip to the crust,
 * and drops crumbs on the plate. Columns are drawn back to front, so the cut
 * faces of the slices left behind show their layers.
 */

import {
  CELL_ASPECT,
  clamp,
  easeOutCubic,
  Grid,
  hash,
  type SceneDef,
  seconds,
  smoothstep,
  TONE,
} from "./kit.ts";

const SLICES = 8;
const SQUASH = 0.55;
const THICK = 0.3;
const RIM = 0.86;
const PLATE = 1.2;
const START = 0.9;
const EACH = 1.05;
const LIFT_FOR = 0.32;
const BITE_EVERY = 0.14;
const OUT = 0.5;
/** Front slice first, then outward around the pie to the back. */
const ORDER = [0, 1, 7, 2, 6, 3, 5, 4];
const TURN = Math.PI / 2 - Math.PI / SLICES;

interface Slice {
  /** Bisector, a unit vector in the plate's plane. */
  bx: number;
  by: number;
  /** Displacement out of the pie, and lift, in height units. */
  out: number;
  lift: number;
  /** Everything nearer the centre than this is eaten. */
  eaten: number;
  gone: boolean;
}

function sliceOf(x: number, y: number): number {
  const angle = Math.atan2(y, x) - TURN;
  const turn = ((angle % (Math.PI * 2)) + Math.PI * 2) % (Math.PI * 2);
  return Math.floor(turn / ((Math.PI * 2) / SLICES));
}

function slices(t: number): Slice[] {
  return Array.from({ length: SLICES }, (_, k) => {
    const mid = TURN + ((k + 0.5) * Math.PI * 2) / SLICES;
    const age = t - (START + ORDER.indexOf(k) * EACH);
    const lifting = age < 0 ? 0 : easeOutCubic(age / LIFT_FOR);
    const bites =
      age < LIFT_FOR ? 0 : Math.floor((age - LIFT_FOR) / BITE_EVERY) + 1;
    return {
      bx: Math.cos(mid),
      by: Math.sin(mid),
      out: OUT * lifting,
      lift: 0.35 * lifting,
      eaten: bites === 0 ? -1 : 0.06 + bites * 0.27,
      gone: bites >= 5,
    };
  });
}

/** What the top of a pie column looks like at (x, y). */
function topCell(
  x: number,
  y: number,
  t: number,
  seed: number,
): [string, number] {
  const r = Math.hypot(x, y);
  const angle = Math.atan2(y, x);
  if (r > RIM) {
    const crimp = Math.floor(((angle + Math.PI) * 22) / Math.PI) % 2 === 0;
    return crimp ? ["@", TONE.ink] : ["o", TONE.muted];
  }
  // Knife cuts between the slices.
  const step = (Math.PI * 2) / SLICES;
  const local = (((angle - TURN) % step) + step) % step;
  const cut = Math.min(local, step - local) * r;
  if (cut < 0.018 && r > 0.04) return [":", TONE.faint];
  const p = 0.27;
  const u = (x + y) / Math.SQRT2 / p;
  const v = (x - y) / Math.SQRT2 / p;
  const inU = u - Math.floor(u) < 0.42;
  const inV = v - Math.floor(v) < 0.42;
  if (inU && inV) {
    const over = (Math.floor(u) + Math.floor(v)) % 2 === 0;
    return over ? ["=", TONE.ink] : ["#", TONE.ink];
  }
  if (inU) return ["=", TONE.ink];
  if (inV) return ["#", TONE.ink];
  const bubble =
    hash(Math.floor(x * 40), Math.floor(y * 40), Math.floor(t * 3) + seed) <
    0.08;
  return bubble ? ["o", TONE.signal] : [".", TONE.faint];
}

/** The side of a pie column, by height: crust, filling, base. */
function wallCell(height: number, r: number): [string, number] {
  if (r > RIM + 0.04) return ["|", TONE.muted];
  if (height > 0.8) return ["=", TONE.ink];
  if (height > 0.25) return ["%", TONE.signal];
  return ["_", TONE.faint];
}

export const pie: SceneDef = {
  duration: 10_500,
  still: 4800,
  create(seed) {
    return (ms, cols, rows) => {
      const grid = new Grid(cols, rows);
      const t = seconds(ms);
      if (grid.cols === 0 || grid.rows === 0) return grid.frame();
      const scale = Math.min(
        grid.cols / (2 * (1 + OUT) + 0.2),
        (grid.rows * 0.62 * CELL_ASPECT) / ((1 + OUT) * 2 * SQUASH + THICK * 2),
      );
      const cx = grid.cols / 2;
      const cy = grid.rows * 0.55;
      const sx = (x: number) => cx + x * scale;
      const sy = (y: number, h: number) =>
        cy + ((y * SQUASH - h * THICK) * scale) / CELL_ASPECT;
      const list = slices(t);
      // 1 where the plate shows, 2 where pie shows, for the crumbs.
      const layer = new Uint8Array(grid.cols * grid.rows);
      const mark = (x: number, y: number, value: number) => {
        const gx = Math.floor(x);
        const gy = Math.floor(y);
        if (grid.inside(gx, gy)) layer[gy * grid.cols + gx] = value;
      };

      const column = (
        x: number,
        y: number,
        base: number,
        sliceX: number,
        sliceY: number,
      ) => {
        const top = sy(y, base + 1);
        const foot = sy(y, base);
        const r = Math.hypot(sliceX, sliceY);
        for (let row = Math.floor(top) + 1; row <= Math.floor(foot); row += 1) {
          const height = clamp((foot - row) / Math.max(foot - top, 1e-6));
          const [char, tone] = wallCell(height, r);
          grid.set(sx(x), row, char, tone);
          mark(sx(x), row, 2);
        }
        const [char, tone] = topCell(sliceX, sliceY, t, seed);
        grid.set(sx(x), top, char, tone);
        mark(sx(x), top, 2);
      };

      const stepX = 0.5 / scale;
      const stepY = (0.5 * CELL_ASPECT) / (SQUASH * scale);
      const reach = PLATE + 0.5;
      for (let y = -reach; y <= reach; y += stepY) {
        for (let x = -reach; x <= reach; x += stepX) {
          const r = Math.hypot(x, y);
          if (r <= PLATE) {
            const rim = r > PLATE - 0.1;
            if (rim) {
              grid.set(sx(x), sy(y, 0), "=", TONE.faint);
              mark(sx(x), sy(y, 0), 1);
            } else if (r > 1) {
              mark(sx(x), sy(y, 0), 1);
            }
          }
          // The pie still in its dish.
          if (r <= 1) {
            const slice = list[sliceOf(x, y)];
            if (slice.out === 0 && slice.eaten < 0) column(x, y, 0, x, y);
            else mark(sx(x), sy(y, 0), 1);
          }
          // A slice that has been lifted out, less what has been eaten.
          for (const slice of list) {
            if (slice.out === 0 || slice.gone) continue;
            const ox = x - slice.bx * slice.out;
            const oy = y - slice.by * slice.out;
            const or = Math.hypot(ox, oy);
            if (or > 1 || list[sliceOf(ox, oy)] !== slice) continue;
            const along = ox * slice.bx + oy * slice.by;
            const across = -ox * slice.by + oy * slice.bx;
            const teeth = 0.06 * Math.cos(across * 26);
            if (along < slice.eaten + teeth) continue;
            column(x, y, slice.lift, ox, oy);
          }
        }
      }

      // Crumbs fall from each bite onto the plate.
      list.forEach((slice, k) => {
        const start = START + ORDER.indexOf(k) * EACH + LIFT_FOR;
        for (let bite = 0; bite < 5; bite += 1) {
          const at = start + bite * BITE_EVERY;
          if (t < at) continue;
          const front = 0.06 + (bite + 1) * 0.27;
          for (let i = 0; i < 4; i += 1) {
            const fall = clamp((t - at) / 0.4);
            const spread = (hash(k, bite, i + seed) - 0.5) * 0.5;
            const reachOut = Math.min(
              PLATE - 0.15,
              slice.out + Math.min(front, 1) * (0.7 + hash(k, i, bite) * 0.3),
            );
            const wx = slice.bx * reachOut - slice.by * spread;
            const wy = slice.by * reachOut + slice.bx * spread;
            const h = slice.lift * (1 - fall * fall);
            const gx = sx(wx);
            const gy = sy(wy, h);
            const cell = Math.floor(gy) * grid.cols + Math.floor(gx);
            if (
              fall < 1 ||
              (grid.inside(Math.floor(gx), Math.floor(gy)) && layer[cell] !== 2)
            ) {
              grid.set(gx, gy, i % 2 === 0 ? "," : ".", TONE.muted);
            }
          }
        }
      });

      // Steam off the fresh pie, fading as it is eaten.
      const steam = 1 - smoothstep(3, 5.5, t);
      if (steam > 0) {
        for (let k = 0; k < 3; k += 1) {
          const x0 = cx + (k - 1) * scale * 0.35;
          const y0 = sy(-0.2, 1) - 1;
          const height = Math.floor(grid.rows * 0.18 * steam);
          for (let j = 0; j < height; j += 1) {
            const phase = j * 0.5 - t * 3.2 + k * 2.1;
            grid.set(
              x0 + Math.sin(phase) * 1.4,
              y0 - j,
              Math.cos(phase) > 0 ? "(" : ")",
              j > height * 0.6 ? TONE.dim : TONE.faint,
            );
          }
        }
      }
      return grid.frame();
    };
  },
};
