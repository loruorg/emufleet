/**
 * Marshmallow: a campfire made by a cellular automaton (each cell takes the
 * heat of a cell below it, less a random loss, shifted by a random draught)
 * rises from the logs. A marshmallow on a stick toasts where the flames
 * touch it, catches fire, is blown out, and smokes.
 */

import {
  CELL_ASPECT,
  clamp,
  Grid,
  hash,
  line,
  rng,
  type SceneDef,
  seconds,
  shade,
  smoothstep,
  stepped,
  TONE,
  toneOf,
} from "./kit.ts";

const CATCH = 7.0;
const BLOW = 8.3;
const TOAST = ["@", "%", "#", "&", "8"];

interface Layout {
  cx: number;
  source: number;
  top: number;
  half: number;
  mx: number;
  my: number;
  mw: number;
  mh: number;
}

function layout(cols: number, rows: number, t: number): Layout {
  const mw = Math.max(5, Math.round(cols * 0.17));
  const mh = Math.max(3, Math.round((mw * 0.8) / CELL_ASPECT));
  return {
    cx: cols / 2,
    source: rows - 3,
    top: Math.floor(rows * 0.3),
    half: Math.max(3, cols * 0.27),
    mx: Math.round(cols * 0.46 - mw / 2 + Math.sin(t * 0.9) * 0.6),
    my: Math.round(rows * 0.5 - mh / 2 + Math.sin(t * 1.3) * 0.5),
    mw,
    mh,
  };
}

interface Fire {
  cols: number;
  rows: number;
  heat: Float32Array;
  toast: Float32Array;
  random: () => number;
}

export const marshmallow: SceneDef = {
  duration: 10_500,
  still: 6600,
  create(seed) {
    const fire = stepped<Fire>(
      (cols, rows) => {
        const at = layout(cols, rows, 0);
        return {
          cols,
          rows,
          heat: new Float32Array(cols * rows),
          toast: new Float32Array(at.mw * at.mh),
          random: rng(seed),
        };
      },
      (state, time, dt) => {
        const { cols, rows, heat, random } = state;
        if (cols === 0 || rows < 4) return;
        const at = layout(cols, rows, time);
        const ignite = smoothstep(0, 1.2, time);
        // The embers along the logs.
        for (let x = 0; x < cols; x += 1) {
          const edge = 1 - clamp(Math.abs(x + 0.5 - at.cx) / at.half);
          const flicker = 0.75 + 0.25 * random();
          heat[at.source * cols + x] =
            edge > 0 ? clamp(edge * 1.6) * flicker * ignite : 0;
        }
        // The marshmallow burns from its top edge for a while.
        if (time >= CATCH && time < BLOW) {
          for (let x = at.mx + 1; x < at.mx + at.mw - 1; x += 1) {
            if (x >= 0 && x < cols && at.my - 1 >= 0) {
              heat[(at.my - 1) * cols + x] = 0.7 + 0.3 * random();
            }
          }
        }
        const reach = Math.max(4, at.source - at.top);
        const loss = 1.6 / reach;
        for (let y = 0; y < at.source; y += 1) {
          for (let x = 0; x < cols; x += 1) {
            const to = Math.min(
              cols - 1,
              Math.max(0, x + Math.floor(random() * 3) - 1),
            );
            const below = heat[(y + 1) * cols + x];
            const cool = random() < 0.5 ? loss * (0.5 + random()) : 0;
            heat[y * cols + to] = Math.max(0, below - cool);
          }
        }
        // Toast follows the heat that reaches each cell of the marshmallow.
        for (let v = 0; v < at.mh; v += 1) {
          for (let u = 0; u < at.mw; u += 1) {
            const x = at.mx + u;
            const y = at.my + v + 1;
            if (x < 0 || x >= cols || y < 0 || y >= rows) continue;
            const near = heat[y * cols + x];
            const i = v * at.mw + u;
            state.toast[i] = clamp(state.toast[i] + near * dt * 0.3);
          }
        }
      },
    );

    return (ms, cols, rows) => {
      const grid = new Grid(cols, rows);
      const t = seconds(ms);
      if (grid.cols === 0 || grid.rows < 4) return grid.frame();
      const state = fire(t, grid.cols, grid.rows);
      const at = layout(grid.cols, grid.rows, t);

      for (let y = 0; y < grid.rows; y += 1) {
        for (let x = 0; x < grid.cols; x += 1) {
          const heat = state.heat[y * grid.cols + x];
          if (heat < 0.08) continue;
          grid.set(x, y, shade(heat), toneOf(heat * 0.95));
        }
      }

      // Sparks that rise out of the flames and go out.
      for (let i = 0; i < 14; i += 1) {
        const life = 1.2 + hash(i, seed) * 0.9;
        const cycle = Math.floor((t + hash(i, seed, 1) * life) / life);
        const age = (t + hash(i, seed, 1) * life) / life - cycle;
        if (t < 1 || hash(i, cycle, seed) < 0.3) continue;
        const sx =
          at.cx +
          (hash(i, cycle, 2) - 0.5) * at.half * 1.4 +
          Math.sin(age * 7 + i) * 1.5;
        const sy =
          at.top +
          (at.source - at.top) * 0.5 -
          age * (at.source - at.top) * 0.9;
        grid.set(
          sx,
          sy,
          age < 0.5 ? "'" : ".",
          age < 0.5 ? TONE.ink : TONE.faint,
        );
      }

      // Logs under the fire, and their glow.
      const logs = Math.round(at.half * 1.1);
      for (let x = Math.floor(at.cx - logs); x <= at.cx + logs; x += 1) {
        const glow = hash(x, Math.floor(t * 6), seed) < 0.25;
        grid.set(
          x,
          grid.rows - 1,
          glow ? "*" : "=",
          glow ? TONE.ink : TONE.faint,
        );
      }
      grid.set(at.cx - logs - 1, grid.rows - 1, "(", TONE.faint);
      grid.set(at.cx + logs + 1, grid.rows - 1, ")", TONE.faint);
      for (
        let x = Math.floor(at.cx - logs * 0.6);
        x <= at.cx + logs * 0.6;
        x += 1
      ) {
        const glow = hash(x, Math.floor(t * 5), seed + 1) < 0.3;
        grid.set(
          x,
          grid.rows - 2,
          glow ? "*" : "=",
          glow ? TONE.signal : TONE.muted,
        );
      }

      // The stick, from the top right into the side of the marshmallow.
      line(
        grid,
        grid.cols - 1,
        Math.floor(grid.rows * 0.08),
        at.mx + at.mw - 1,
        at.my + at.mh / 2,
        TONE.muted,
      );

      // The marshmallow, white at first, darker where it has toasted.
      for (let v = 0; v < at.mh; v += 1) {
        for (let u = 0; u < at.mw; u += 1) {
          const x = at.mx + u;
          const y = at.my + v;
          const top = v === 0;
          const bottom = v === at.mh - 1;
          const side = u === 0 || u === at.mw - 1;
          const toast = state.toast[v * at.mw + u] ?? 0;
          const step = Math.min(
            TOAST.length - 1,
            Math.floor(toast * TOAST.length),
          );
          const tone = [
            TONE.signal,
            TONE.ink,
            TONE.muted,
            TONE.faint,
            TONE.dim,
          ][step];
          if ((top || bottom) && side) {
            grid.set(x, y, top ? "." : "'", tone);
          } else if (top || bottom) {
            grid.set(x, y, top ? "-" : "_", tone);
          } else if (side) {
            grid.set(x, y, u === 0 ? "(" : ")", tone);
          } else {
            grid.set(x, y, TOAST[step], tone);
          }
        }
      }

      // Blown out: smoke curls up from the marshmallow.
      const smoke = t - BLOW;
      if (smoke > 0) {
        for (let k = 0; k < 3; k += 1) {
          const x0 = at.mx + (at.mw * (k + 1)) / 4;
          const height = Math.min(at.my, Math.floor(smoke * 9));
          for (let j = 1; j <= height; j += 1) {
            const sway =
              Math.sin(j * 0.55 - smoke * 3 + k * 2) * (1 + j * 0.08);
            const slope = Math.cos(j * 0.55 - smoke * 3 + k * 2);
            const fade = j / Math.max(height, 1);
            grid.set(
              x0 + sway,
              at.my - j,
              slope > 0 ? "(" : ")",
              fade > 0.6 ? TONE.dim : TONE.faint,
            );
          }
        }
      }
      return grid.frame();
    };
  },
};
