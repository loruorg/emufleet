/**
 * Konami code: a phone slab flies in and turns in space. Every face is
 * sampled, shaded by its normal against one light and kept per cell by a
 * z-buffer. The lit glass carries the mark; highlights on the glass break
 * into glints. It ends facing the viewer while the light sweeps across it.
 */

import {
  CELL_ASPECT,
  clamp,
  easeInOutCubic,
  easeOutCubic,
  Grid,
  lerp,
  type SceneDef,
  seconds,
  TONE,
} from "./kit.ts";
import { inMarkBox, MARK_RATIO } from "./mark.ts";
import {
  inRoundedRect,
  type Material,
  outline,
  Raster,
  rotation,
  turn,
} from "./raster.ts";

const WIDTH = 0.48;
const HEIGHT = 1;
const DEPTH = 0.1;
const RADIUS = 0.13 * WIDTH;
const BEZEL = 0.026;
const BEVEL = 0.018;

const BODY: Material = { albedo: 0.42, spec: 0.22, power: 10 };
const FRAME: Material = { albedo: 0.55, spec: 0.5, power: 18 };
const GLASS: Material = { albedo: 0.07, spec: 1.05, power: 60 };
const LIT: Material = { albedo: 0.1, spec: 0.6, power: 60, glow: 0.84 };
const LENS: Material = { albedo: 0.12, spec: 0.9, power: 40 };
/** The mark pressed into the back, darker than the body round it. */
const STAMP: Material = { albedo: 0.16, spec: 0.5, power: 30 };

const FLY_IN = 1.1;
const SETTLE = 10.2;
const END = 12.4;

function yawAt(t: number): number {
  const spin = (u: number) => 1.2 * u + 0.25 * Math.sin(u * 0.9);
  if (t < FLY_IN) {
    // Fast at first, braking into the steady turn.
    const u = clamp(t / FLY_IN);
    return -Math.PI * 3 * (1 - u) ** 2 + spin(0);
  }
  if (t < SETTLE) return spin(t - FLY_IN);
  const from = spin(SETTLE - FLY_IN);
  const target = Math.ceil((from + 0.9) / (Math.PI * 2)) * Math.PI * 2;
  return lerp(from, target, easeInOutCubic((t - SETTLE) / 1.4));
}

function pitchAt(t: number): number {
  const free = 0.34 * Math.sin(0.7 * t);
  if (t < SETTLE) return free;
  return lerp(
    0.34 * Math.sin(0.7 * SETTLE),
    0.1,
    easeInOutCubic((t - SETTLE) / 1.4),
  );
}

function rollAt(t: number): number {
  const free = 0.14 * Math.sin(0.45 * t + 0.6);
  if (t < SETTLE) return free;
  return lerp(
    0.14 * Math.sin(0.45 * SETTLE + 0.6),
    0,
    easeInOutCubic((t - SETTLE) / 1.4),
  );
}

export const konami: SceneDef = {
  duration: END * 1000,
  // Facing the viewer, glass lit, as the light crosses it.
  still: (END - 0.4) * 1000,
  create() {
    return (ms, cols, rows) => {
      const grid = new Grid(cols, rows);
      const t = seconds(ms);
      if (grid.cols === 0 || grid.rows === 0) return grid.frame();

      const scale = Math.min(grid.rows * 0.66 * CELL_ASPECT, grid.cols * 1.05);
      const raster = new Raster(grid, scale, 3.2);
      raster.cy = grid.rows * 0.47;
      // The light swings across the glass while the slab settles.
      const swing = easeInOutCubic((t - (SETTLE + 0.6)) / 1.6);
      raster.setLight([lerp(-0.5, 0.75, swing), lerp(0.55, 0.35, swing), -0.7]);

      const away = t < FLY_IN ? 7 * (1 - easeOutCubic(t / FLY_IN)) : 0;
      const bob = 0.02 * Math.sin(t * 1.7);
      const m = rotation(yawAt(t), pitchAt(t), rollAt(t));
      const p = new Float64Array(3);
      const n = new Float64Array(3);
      const put = (
        x: number,
        y: number,
        z: number,
        nx: number,
        ny: number,
        nz: number,
        material: Material,
      ) => {
        turn(m, x, y, z, p);
        turn(m, nx, ny, nz, n);
        raster.sample(
          p[0],
          p[1] + bob,
          p[2] + away,
          n[0],
          n[1],
          n[2],
          material,
        );
      };

      const step = raster.step(away);
      const a = WIDTH / 2;
      const b = HEIGHT / 2;
      const front = -DEPTH / 2;
      const back = DEPTH / 2;
      const screenW = WIDTH - BEZEL * 2;
      const screenH = HEIGHT - BEZEL * 2;
      const markH = screenH * 0.36;
      const markW = markH * MARK_RATIO;
      const backMarkH = HEIGHT * 0.22;
      const backMarkW = backMarkH * MARK_RATIO;
      const lensX = -a + 0.1;
      const lensY = b - 0.1;

      // A face that points away cannot win a cell, so it is not sampled.
      const facing = turn(m, 0, 0, -1, new Float64Array(3))[2];
      const showFront = facing < 0.2;
      const showBack = facing > -0.2;
      // Cells are twice as tall as wide, so rows need half the samples.
      const rowStep = step * 1.6;
      for (let y = -b; y <= b; y += rowStep) {
        for (let x = -a; x <= a; x += step) {
          if (!inRoundedRect(x, y, WIDTH - BEVEL, HEIGHT - BEVEL, RADIUS)) {
            continue;
          }
          if (showFront) {
            // Glass, lit with the mark, inside the bezel.
            let face = BODY;
            if (inRoundedRect(x, y, screenW, screenH, RADIUS - BEZEL)) {
              const u = (x + markW / 2) / markW;
              const v = (markH / 2 - y + 0.04) / markH;
              const lit =
                u >= 0 && u <= 1 && v >= 0 && v <= 1 && inMarkBox(u, v);
              face = lit ? LIT : GLASS;
            }
            put(x, y, front, 0, 0, -1, face);
          }
          if (!showBack) continue;
          // The back: matte, a raised camera ring, and the mark in relief.
          const lens = Math.hypot(x - lensX, y - lensY);
          if (lens < 0.05) {
            const ring = lens > 0.034;
            const k = ring ? 0.5 : 0;
            put(
              x,
              y,
              back + (ring ? 0.006 : 0.002),
              ((x - lensX) / 0.05) * k,
              ((y - lensY) / 0.05) * k,
              1,
              ring ? FRAME : LENS,
            );
            continue;
          }
          // Mirrored in object space, so it reads true from behind.
          const u = (backMarkW / 2 - x) / backMarkW;
          const v = (backMarkH / 2 - y) / backMarkH;
          const stamped =
            u >= 0 && u <= 1 && v >= 0 && v <= 1 && inMarkBox(u, v);
          put(x, y, back, 0, 0, 1, stamped ? STAMP : BODY);
        }
      }

      // The frame: straight walls with a bevel that turns toward each face.
      for (const point of outline(WIDTH, HEIGHT, RADIUS, step)) {
        for (let z = front; z <= back; z += step * 1.2) {
          const toFront = (z - front) / BEVEL;
          const toBack = (back - z) / BEVEL;
          let nz = 0;
          let inset = 0;
          if (toFront < 1) {
            nz = -(1 - toFront);
            inset = (1 - toFront) * BEVEL * 0.5;
          } else if (toBack < 1) {
            nz = 1 - toBack;
            inset = (1 - toBack) * BEVEL * 0.5;
          }
          const k = Math.sqrt(Math.max(0, 1 - nz * nz));
          put(
            point.x - point.nx * inset,
            point.y - point.ny * inset,
            z,
            point.nx * k,
            point.ny * k,
            nz,
            FRAME,
          );
        }
      }

      raster.resolve();

      // The strongest glint flares into a four-point star.
      const flare = raster.brightest();
      if (flare) {
        const arm = flare.power > 1 ? 2 : 1;
        for (let i = 1; i <= arm; i += 1) {
          const tone = i === arm ? TONE.ink : TONE.signal;
          grid.set(flare.x - i * 2, flare.y, "-", tone);
          grid.set(flare.x - i * 2 + 1, flare.y, "-", tone);
          grid.set(flare.x + i * 2, flare.y, "-", tone);
          grid.set(flare.x + i * 2 - 1, flare.y, "-", tone);
          grid.set(flare.x, flare.y - i, "|", tone);
          grid.set(flare.x, flare.y + i, "|", tone);
        }
        grid.set(flare.x, flare.y, "*", TONE.signal);
      }

      // A soft shadow on the floor under the slab.
      const floor = Math.min(
        grid.rows - 2,
        Math.floor(raster.cy + (scale * 0.62) / CELL_ASPECT),
      );
      const shadow = Math.floor(scale * 0.2 * (1 - away / 7));
      for (let i = -shadow; i <= shadow; i += 1) {
        const x = Math.floor(grid.cols / 2 + i);
        const edge = Math.abs(i) / Math.max(shadow, 1);
        if (grid.char(x, floor) === " ") {
          grid.set(
            x,
            floor,
            edge > 0.7 ? "." : edge > 0.35 ? "-" : "=",
            TONE.dim,
          );
        }
      }
      return grid.frame();
    };
  },
};
