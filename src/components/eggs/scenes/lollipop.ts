/**
 * Lollipop: a round candy on a stick, its two-armed logarithmic swirl turning
 * so the stripes seem to pour inward forever. The disc is lit as a sphere,
 * with a highlight that slides as it wobbles; faint rings pulse outward.
 */

import {
  CELL_ASPECT,
  clamp,
  easeOutBack,
  Grid,
  type SceneDef,
  seconds,
  shade,
  smoothstep,
  TONE,
  toneOf,
} from "./kit.ts";

const ARMS = 2;

export const lollipop: SceneDef = {
  duration: 9500,
  still: 2600,
  create(seed) {
    const phase = (seed % 628) / 100;
    return (ms, cols, rows) => {
      const grid = new Grid(cols, rows);
      const t = seconds(ms);
      const grow = easeOutBack(t / 0.9, 1.2);
      const breathe = 1 + 0.035 * Math.sin(t * 2.2);
      const radius =
        Math.min(grid.cols * 0.42, grid.rows * 0.34 * CELL_ASPECT) *
        grow *
        breathe;
      const cx = grid.cols / 2 + 1.2 * Math.sin(t * 0.8) * grow;
      const cy = grid.rows * 0.4;
      const spin = phase + t * (2.4 + 0.6 * Math.sin(t * 0.45));
      const twist = 3.4 + 1.4 * Math.sin(t * 0.6);
      // The light circles a little, so the highlight slides on the candy.
      const lx = -0.45 + 0.2 * Math.sin(t * 0.9);
      const ly = -0.55 + 0.15 * Math.cos(t * 0.7);
      const lz = Math.sqrt(Math.max(0, 1 - lx * lx - ly * ly));

      // Rings that pulse out from the candy across the background.
      const ringGap = 10;
      for (let y = 0; y < grid.rows; y += 1) {
        for (let x = 0; x < grid.cols; x += 1) {
          const d = Math.hypot(x + 0.5 - cx, (y + 0.5 - cy) * CELL_ASPECT);
          if (d <= radius + 1) continue;
          const wave = (d - radius) / ringGap - t * 1.1;
          const frac = wave - Math.floor(wave);
          const fade = 1 - clamp((d - radius) / (radius * 1.3));
          if (frac < 0.07 && fade > 0.05) {
            grid.set(x, y, fade > 0.6 ? ":" : ".", TONE.dim);
          }
        }
      }

      // The stick, under the candy, lit from the same side.
      const stickTop = Math.floor(cy + (radius * 0.8) / CELL_ASPECT);
      const stickLength = Math.floor(
        (grid.rows - stickTop) * smoothstep(0.2, 1, t),
      );
      for (let y = stickTop; y < stickTop + stickLength; y += 1) {
        grid.set(cx - 1, y, "|", TONE.ink);
        grid.set(cx, y, "|", TONE.faint);
      }

      for (let y = 0; y < grid.rows; y += 1) {
        for (let x = 0; x < grid.cols; x += 1) {
          const dx = x + 0.5 - cx;
          const dy = (y + 0.5 - cy) * CELL_ASPECT;
          const d = Math.hypot(dx, dy);
          if (d > radius) continue;
          const r = d / Math.max(radius, 1e-6);
          const angle = Math.atan2(dy, dx);
          const swirl =
            angle * ARMS + twist * Math.log(r + 0.04) * ARMS - spin * ARMS;
          const band = smoothstep(-0.25, 0.25, Math.cos(swirl));
          // Sphere shading with a sharp highlight.
          const nx = dx / radius;
          const ny = dy / radius;
          const nz = Math.sqrt(Math.max(0, 1 - nx * nx - ny * ny));
          const diffuse = Math.max(0, nx * lx + ny * ly + nz * lz);
          const hz = lz + 1;
          const hl = Math.hypot(lx, ly, hz);
          const spec = Math.max(0, (nx * lx + ny * ly + nz * hz) / hl) ** 40;
          const base = 0.22 + 0.78 * diffuse;
          const lum = clamp(base * (0.12 + 0.88 * band) + spec * 0.9);
          if (spec > 0.7) {
            grid.set(x, y, spec > 0.92 ? "@" : "*", TONE.signal);
          } else if (r > 0.94) {
            grid.set(x, y, "o", TONE.muted);
          } else {
            grid.set(x, y, shade(Math.max(lum, 0.12)), toneOf(lum));
          }
        }
      }
      return grid.frame();
    };
  },
};
