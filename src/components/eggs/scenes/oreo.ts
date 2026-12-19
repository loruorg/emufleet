/**
 * Oreo: a sandwich cookie on a turntable. The top wafer twists, lifts and
 * turns over to show the cream left on its underside, while the cream on the
 * bottom wafer keeps the spiral the twist dragged into it. Then the wafer
 * settles back. Wafers, cream and the embossed pattern are shaded in 3D.
 */

import {
  CELL_ASPECT,
  clamp,
  easeInOutCubic,
  easeOutBack,
  Grid,
  hash,
  lerp,
  type SceneDef,
  seconds,
  smoothstep,
} from "./kit.ts";
import {
  type Material,
  Raster,
  type Rotation,
  rotation,
  turn,
} from "./raster.ts";

const WAFER = 0.2;
const CREAM = 0.12;
const CREAM_R = 0.9;

const DARK: Material = { albedo: 0.26, spec: 0.12, power: 10 };
const RAISED: Material = { albedo: 0.85, spec: 0.25, power: 10 };
const WHITE: Material = { albedo: 0.95, spec: 0.35, power: 16 };
const GROOVE: Material = { albedo: 0.55, spec: 0.1, power: 16 };

/** The embossed pattern on the outside of a wafer. */
function embossed(r: number, angle: number): boolean {
  if (r > 0.86) return Math.cos(angle * 36) > 0.2;
  if (r > 0.7 && r < 0.75) return true;
  if (r > 0.52 && r < 0.64) return Math.cos(angle * 16) > 0.55;
  const petal = 0.44 * (0.5 + 0.5 * Math.abs(Math.cos(angle * 2)));
  if (r < 0.08) return true;
  return r > 0.14 && r < petal;
}

interface Pose {
  twist: number;
  lift: number;
  flip: number;
  under: number;
}

function poseAt(t: number): Pose {
  const twist =
    2.8 * easeInOutCubic((t - 1.4) / 2) - 2.8 * easeInOutCubic((t - 8.4) / 1.4);
  const apart = smoothstep(3.3, 4.8, t) * (1 - smoothstep(7.9, 9.4, t));
  return {
    twist,
    lift: 0.7 * apart,
    flip: -2.3 * easeInOutCubic(apart),
    under:
      -0.5 * easeInOutCubic((t - 1.4) / 2) +
      0.5 * easeInOutCubic((t - 8.4) / 1.4),
  };
}

export const oreo: SceneDef = {
  duration: 10_400,
  still: 6000,
  create(seed) {
    return (ms, cols, rows) => {
      const grid = new Grid(cols, rows);
      const t = seconds(ms);
      if (grid.cols === 0 || grid.rows === 0) return grid.frame();
      const grow = easeOutBack(t / 0.8, 1.3);
      const scale =
        Math.min(grid.cols * 0.38, grid.rows * 0.42 * CELL_ASPECT) *
        Math.max(grow, 0.05);
      const raster = new Raster(grid, scale, 4);
      raster.cy = grid.rows * 0.58;
      raster.setLight([-0.35, 0.6, -0.72]);
      const pose = poseAt(t);
      const camera = rotation(0.3 * t, -0.62, 0);
      const step = raster.step(0) * 1.1;
      const p = new Float64Array(3);
      const n = new Float64Array(3);
      const q = new Float64Array(3);
      const m = new Float64Array(3);

      /** Sample a local point of a part posed by `part`, offset by `lift`. */
      const put = (
        part: Rotation,
        lift: number,
        x: number,
        y: number,
        z: number,
        nx: number,
        ny: number,
        nz: number,
        material: Material,
      ) => {
        turn(part, x, y, z, q);
        turn(part, nx, ny, nz, m);
        turn(camera, q[0], q[1] + lift, q[2], p);
        turn(camera, m[0], m[1], m[2], n);
        raster.sample(p[0], p[1], p[2], n[0], n[1], n[2], material);
      };

      const disc = (
        part: Rotation,
        lift: number,
        y: number,
        radius: number,
        up: boolean,
        material: (r: number, angle: number) => Material,
        inner = 0,
      ) => {
        for (let x = -radius; x <= radius; x += step) {
          for (let z = -radius; z <= radius; z += step) {
            const r = Math.hypot(x, z);
            if (r > radius || r < inner) continue;
            put(
              part,
              lift,
              x,
              y,
              z,
              0,
              up ? 1 : -1,
              0,
              material(r / radius, Math.atan2(z, x)),
            );
          }
        }
      };

      const side = (
        part: Rotation,
        lift: number,
        from: number,
        to: number,
        radius: number,
        ridges: number,
        material: Material,
      ) => {
        const count = Math.ceil((Math.PI * 2 * radius) / step);
        for (let i = 0; i < count; i += 1) {
          const angle = (i / count) * Math.PI * 2;
          const c = Math.cos(angle);
          const s = Math.sin(angle);
          const ripple = ridges > 0 ? 0.45 * Math.sin(angle * ridges) : 0;
          for (let y = from; y <= to; y += step * 1.4) {
            put(
              part,
              lift,
              c * radius,
              y,
              s * radius,
              c - ripple * s,
              0,
              s + ripple * c,
              material,
            );
          }
        }
      };

      const below = rotation(pose.under, 0, 0);
      const above = rotation(pose.twist, pose.flip, 0);
      const base = -0.26;

      // The bottom wafer and the cream it keeps.
      // Seen from above, the floor side never shows, and the cream covers
      // all but a ring of the bottom wafer, so neither is sampled.
      side(below, base, 0, WAFER, 1, 40, DARK);
      disc(below, base, WAFER, 1, true, () => DARK, CREAM_R - step);
      side(below, base, WAFER, WAFER + CREAM, CREAM_R, 0, WHITE);
      disc(below, base, WAFER + CREAM, CREAM_R, true, (r, a) => {
        // The twist drags a spiral into the cream.
        const swirl = Math.sin(3 * (a - pose.twist * 1.5 * r) + seed);
        return pose.twist > 0.2 && r > 0.15 && swirl > 0.82 ? GROOVE : WHITE;
      });

      // The top wafer turns about its own centre, so it is modelled there.
      const half = WAFER / 2;
      const lift = base + WAFER + CREAM + half + pose.lift;
      side(above, lift, -half, half, 1, 40, DARK);
      disc(above, lift, half, 1, true, (r, a) =>
        embossed(r, a) ? RAISED : DARK,
      );
      if (pose.flip < -0.3)
        disc(above, lift, -half, 1, false, (r, a) => {
          // Some cream stays stuck to the underside.
          const stuck =
            r < CREAM_R * 0.92 &&
            hash(Math.floor(r * 9), Math.floor((a + Math.PI) * 4), seed) < 0.3;
          return stuck ? WHITE : DARK;
        });

      raster.resolve();

      // Crumbs shaken loose by the twist, on the floor.
      const floor = Math.min(
        grid.rows - 1,
        Math.floor(raster.cy + (scale * 0.95) / CELL_ASPECT),
      );
      const shaken = Math.floor(clamp((t - 1.6) / 2) * 9);
      for (let i = 0; i < shaken; i += 1) {
        const x = grid.cols / 2 + lerp(-1, 1, hash(i, seed)) * scale * 0.9;
        grid.set(x, floor, i % 3 === 0 ? "," : ".", 2);
      }
      return grid.frame();
    };
  },
};
