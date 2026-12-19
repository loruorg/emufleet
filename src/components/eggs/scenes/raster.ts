/**
 * A point-sampled 3D raster for the character grid. Surfaces are sampled
 * densely in object space, rotated, projected with perspective, and kept per
 * cell by a z-buffer; each kept sample carries the luminance its normal earns
 * from one light. Resolving turns luminance into a ramp character and a tone.
 */

import { CELL_ASPECT, clamp, type Grid, shade, TONE, toneOf } from "./kit.ts";

/** A 3x3 rotation, row-major. */
export type Rotation = Float64Array;

/** Yaw about Y, then pitch about X, then roll about Z. */
export function rotation(yaw: number, pitch: number, roll = 0): Rotation {
  const cy = Math.cos(yaw);
  const sy = Math.sin(yaw);
  const cp = Math.cos(pitch);
  const sp = Math.sin(pitch);
  const cr = Math.cos(roll);
  const sr = Math.sin(roll);
  // R = Rz(roll) * Rx(pitch) * Ry(yaw)
  const m = new Float64Array(9);
  m[0] = cr * cy - sr * sp * sy;
  m[1] = -sr * cp;
  m[2] = cr * sy + sr * sp * cy;
  m[3] = sr * cy + cr * sp * sy;
  m[4] = cr * cp;
  m[5] = sr * sy - cr * sp * cy;
  m[6] = -cp * sy;
  m[7] = sp;
  m[8] = cp * cy;
  return m;
}

/** `out = m * (x, y, z)`. */
export function turn(
  m: Rotation,
  x: number,
  y: number,
  z: number,
  out: Float64Array,
): Float64Array {
  out[0] = m[0] * x + m[1] * y + m[2] * z;
  out[1] = m[3] * x + m[4] * y + m[5] * z;
  out[2] = m[6] * x + m[7] * y + m[8] * z;
  return out;
}

export function normalise(
  v: [number, number, number],
): [number, number, number] {
  const length = Math.hypot(v[0], v[1], v[2]) || 1;
  return [v[0] / length, v[1] / length, v[2] / length];
}

export interface Light {
  /** Unit vector from a surface toward the light. */
  dir: [number, number, number];
}

export interface Material {
  albedo: number;
  /** Strength and sharpness of the highlight. */
  spec: number;
  power: number;
  /** Light the surface gives off itself, such as lit glass. */
  glow?: number;
}

/** A sample hit: luminance plus whether it is a specular glint. */
export const GLINT = 0.62;

export class Raster {
  readonly grid: Grid;
  readonly depth: Float32Array;
  readonly lum: Float32Array;
  readonly glint: Float32Array;
  /** Camera distance and pixel scale: cells per unit at the origin. */
  distance: number;
  scale: number;
  cx: number;
  cy: number;
  light: Light;
  private readonly half = new Float64Array(3);

  constructor(grid: Grid, scale: number, distance = 4) {
    this.grid = grid;
    const size = grid.cols * grid.rows;
    this.depth = new Float32Array(size).fill(Number.POSITIVE_INFINITY);
    this.lum = new Float32Array(size);
    this.glint = new Float32Array(size);
    this.distance = distance;
    this.scale = scale;
    this.cx = grid.cols / 2;
    this.cy = grid.rows / 2;
    this.light = { dir: normalise([-0.45, 0.55, -0.7]) };
    const l = this.light.dir;
    // The half vector toward a camera on -z.
    const h = normalise([l[0], l[1], l[2] - 1]);
    this.half[0] = h[0];
    this.half[1] = h[1];
    this.half[2] = h[2];
  }

  setLight(dir: [number, number, number]): void {
    this.light = { dir: normalise(dir) };
    const l = this.light.dir;
    const h = normalise([l[0], l[1], l[2] - 1]);
    this.half[0] = h[0];
    this.half[1] = h[1];
    this.half[2] = h[2];
  }

  /** Object units per cell width at the nearest point of an object at `z`. */
  step(z = 0): number {
    const near = Math.max(0.2, this.distance + z - 1);
    return (0.45 * near) / (this.distance * Math.max(this.scale, 1e-3));
  }

  /**
   * Keep a world-space sample with unit normal (`nx`, `ny`, `nz`) if it is
   * the nearest so far in its cell. Back faces are dropped.
   */
  sample(
    x: number,
    y: number,
    z: number,
    nx: number,
    ny: number,
    nz: number,
    material: Material,
  ): void {
    const depth = z + this.distance;
    if (depth <= 0.05) return;
    // Toward the camera, which sits at (0, 0, -distance).
    const vx = -x;
    const vy = -y;
    const vz = -this.distance - z;
    if (nx * vx + ny * vy + nz * vz <= 0) return;
    const f = this.distance / depth;
    const sx = Math.floor(this.cx + x * this.scale * f);
    const sy = Math.floor(this.cy - (y * this.scale * f) / CELL_ASPECT);
    const grid = this.grid;
    if (sx < 0 || sy < 0 || sx >= grid.cols || sy >= grid.rows) return;
    const at = sy * grid.cols + sx;
    if (depth >= this.depth[at]) return;
    this.depth[at] = depth;
    const l = this.light.dir;
    const diffuse = Math.max(0, nx * l[0] + ny * l[1] + nz * l[2]);
    const h = this.half;
    const facing = Math.max(0, nx * h[0] + ny * h[1] + nz * h[2]);
    const highlight = material.spec * facing ** material.power;
    this.lum[at] =
      (material.glow ?? 0) +
      material.albedo * (0.14 + 0.86 * diffuse) +
      highlight;
    this.glint[at] = highlight;
  }

  /** Write every kept sample into the grid. */
  resolve(): void {
    const grid = this.grid;
    for (let at = 0; at < this.depth.length; at += 1) {
      if (this.depth[at] === Number.POSITIVE_INFINITY) continue;
      const x = at % grid.cols;
      const y = Math.floor(at / grid.cols);
      const lum = clamp(this.lum[at]);
      if (this.glint[at] > GLINT) {
        grid.set(x, y, this.glint[at] > 0.9 ? "*" : "+", TONE.signal);
        continue;
      }
      const char = shade(Math.max(lum, 0.1));
      grid.set(x, y, char, toneOf(lum));
    }
  }

  /** The cell with the strongest glint, if any glint is strong. */
  brightest(): { x: number; y: number; power: number } | null {
    let best = -1;
    let power = 0.86;
    for (let at = 0; at < this.glint.length; at += 1) {
      if (this.glint[at] > power) {
        power = this.glint[at];
        best = at;
      }
    }
    if (best < 0) return null;
    return {
      x: best % this.grid.cols,
      y: Math.floor(best / this.grid.cols),
      power,
    };
  }
}

/** A point on the outline of a rounded rectangle, with its outward normal. */
export interface OutlinePoint {
  x: number;
  y: number;
  nx: number;
  ny: number;
}

/**
 * Points every `spacing` units around a rounded rectangle centred on the
 * origin, `width` by `height`, corner radius `radius`.
 */
export function outline(
  width: number,
  height: number,
  radius: number,
  spacing: number,
): OutlinePoint[] {
  const a = width / 2;
  const b = height / 2;
  const r = Math.min(radius, a, b);
  const points: OutlinePoint[] = [];
  const straight = (
    x0: number,
    y0: number,
    x1: number,
    y1: number,
    nx: number,
    ny: number,
  ) => {
    const length = Math.hypot(x1 - x0, y1 - y0);
    const count = Math.max(1, Math.ceil(length / spacing));
    for (let i = 0; i < count; i += 1) {
      const t = i / count;
      points.push({ x: x0 + (x1 - x0) * t, y: y0 + (y1 - y0) * t, nx, ny });
    }
  };
  const arc = (cx: number, cy: number, from: number) => {
    const count = Math.max(2, Math.ceil(((Math.PI / 2) * r) / spacing));
    for (let i = 0; i < count; i += 1) {
      const angle = from + (i / count) * (Math.PI / 2);
      const nx = Math.cos(angle);
      const ny = Math.sin(angle);
      points.push({ x: cx + r * nx, y: cy + r * ny, nx, ny });
    }
  };
  straight(a, -b + r, a, b - r, 1, 0);
  arc(a - r, b - r, 0);
  straight(a - r, b, -a + r, b, 0, 1);
  arc(-a + r, b - r, Math.PI / 2);
  straight(-a, b - r, -a, -b + r, -1, 0);
  arc(-a + r, -b + r, Math.PI);
  straight(-a + r, -b, a - r, -b, 0, -1);
  arc(a - r, -b + r, (3 * Math.PI) / 2);
  return points;
}

/** Whether (x, y) lies inside a centred rounded rectangle. */
export function inRoundedRect(
  x: number,
  y: number,
  width: number,
  height: number,
  radius: number,
): boolean {
  const a = width / 2;
  const b = height / 2;
  const ax = Math.abs(x);
  const ay = Math.abs(y);
  if (ax > a || ay > b) return false;
  const r = Math.min(radius, a, b);
  const dx = ax - (a - r);
  const dy = ay - (b - r);
  if (dx <= 0 || dy <= 0) return true;
  return dx * dx + dy * dy <= r * r;
}
