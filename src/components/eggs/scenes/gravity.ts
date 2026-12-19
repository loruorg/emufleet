/**
 * Glyph gravity: the characters on screen tremble, fall, bounce, and pile up
 * on the floor, then fly back to where they were. This scene works in pixels
 * on the glyphs read from the page, not on the character grid; the overlay
 * draws each glyph in its own font at the position given here.
 */

import { clamp, easeInOutCubic, rng } from "./kit.ts";

export interface GlyphBox {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface Placement {
  x: number;
  y: number;
  angle: number;
}

const HOLD = 0.35;
const GRAVITY = 2600;
const BOUNCE_ABOVE = 220;
const BIN = 3;
const STEP = 1 / 120;
const RETURN = 4.4;
const FLIGHT = 0.9;

/** While the glyphs lie on the floor, in milliseconds: the screen is clear. */
export const GRAVITY_CLEAR: readonly [number, number] = [1300, RETURN * 1000];

/** Total length of the scene, in milliseconds. */
export const GRAVITY_DURATION = (RETURN + 0.8 + FLIGHT + 0.35) * 1000;

interface Body {
  x: number;
  y: number;
  vx: number;
  vy: number;
  angle: number;
  spin: number;
  start: number;
  resting: boolean;
  /** Times it has slid off an uneven support. */
  slides: number;
  /** Seconds the flight home waits, so the top line returns first. */
  wait: number;
}

export class GlyphFall {
  readonly glyphs: readonly GlyphBox[];
  readonly width: number;
  readonly height: number;
  private bodies: Body[] = [];
  private bins: Float32Array;
  private now = 0;
  private landed: Placement[] | null = null;
  private readonly seed: number;

  constructor(
    glyphs: readonly GlyphBox[],
    width: number,
    height: number,
    seed: number,
  ) {
    this.glyphs = glyphs;
    this.width = Math.max(1, width);
    this.height = Math.max(1, height);
    this.seed = seed;
    this.bins = new Float32Array(Math.ceil(this.width / BIN) + 1);
    this.reset();
  }

  private reset(): void {
    const random = rng(this.seed);
    this.now = 0;
    this.landed = null;
    this.bins.fill(0);
    this.bodies = this.glyphs.map((glyph) => ({
      x: glyph.x,
      y: glyph.y,
      vx: (random() - 0.5) * 90,
      vy: -random() * 60,
      angle: 0,
      spin: (random() - 0.5) * 7,
      // Lower glyphs let go first, so the page seems to give way upward.
      start: HOLD + 0.55 * random() + 0.3 * (1 - clamp(glyph.y / this.height)),
      resting: false,
      slides: 0,
      wait: 0.8 * clamp(glyph.y / this.height) + 0.2 * random(),
    }));
  }

  /**
   * The highest surface under part of a glyph, from fraction `a` to `b` of
   * its width, as a y value.
   */
  private ground(x: number, width: number, a = 0.2, b = 0.8): number {
    const from = Math.max(0, Math.floor((x + width * a) / BIN));
    const to = Math.min(
      this.bins.length - 1,
      Math.floor((x + width * b) / BIN),
    );
    let top = 0;
    for (let i = from; i <= to; i += 1) top = Math.max(top, this.bins[i]);
    return this.height - top;
  }

  private settle(body: Body, glyph: GlyphBox): void {
    body.resting = true;
    body.angle = clamp(body.angle % (Math.PI * 2), -0.35, 0.35);
    const ground = this.ground(body.x, glyph.width);
    body.y = Math.max(0, ground - glyph.height);
    const surface = this.height - body.y;
    const margin = glyph.width * 0.1;
    const from = Math.max(0, Math.floor((body.x + margin) / BIN));
    const to = Math.min(
      this.bins.length - 1,
      Math.floor((body.x + glyph.width - margin) / BIN),
    );
    for (let i = from; i <= to; i += 1) {
      this.bins[i] = Math.max(this.bins[i], surface);
    }
  }

  private step(dt: number): void {
    const time = this.now;
    this.bodies.forEach((body, index) => {
      if (body.resting || time < body.start) return;
      const glyph = this.glyphs[index];
      body.vy += GRAVITY * dt;
      body.x += body.vx * dt;
      body.y += body.vy * dt;
      body.angle += body.spin * dt;
      const right = this.width - glyph.width;
      if (body.x < 0 || body.x > right) {
        body.x = clamp(body.x, 0, Math.max(0, right));
        body.vx = -body.vx * 0.5;
      }
      const ground = this.ground(body.x, glyph.width);
      if (body.y + glyph.height < ground || body.vy <= 0) return;
      if (body.vy > BOUNCE_ABOVE) {
        body.y = ground - glyph.height;
        body.vy = -body.vy * 0.32;
        body.vx *= 0.7;
        body.spin *= -0.5;
        return;
      }
      // Held higher on one side than the other: slide toward the low side.
      const low = this.ground(body.x, glyph.width, 0.1, 0.5);
      const high = this.ground(body.x, glyph.width, 0.5, 0.9);
      if (Math.abs(low - high) > glyph.height * 0.35 && body.slides < 80) {
        body.slides += 1;
        body.x = clamp(
          body.x + (low > high ? -1.5 : 1.5),
          0,
          Math.max(0, right),
        );
        body.y = Math.min(low, high) - glyph.height;
        body.vy = 0;
        body.vx = 0;
        return;
      }
      // On top of a peak: roll down the steeper flank, so heaps spread
      // into slopes instead of standing as towers.
      const here = this.ground(body.x, glyph.width);
      const before = this.ground(body.x - glyph.width, glyph.width);
      const after = this.ground(body.x + glyph.width, glyph.width);
      const drop = Math.max(before, after) - here;
      if (drop > glyph.height * 1.2 && body.slides < 80) {
        body.slides += 1;
        const side = before > after ? -1 : 1;
        body.x = clamp(
          body.x + side * glyph.width * 0.5,
          0,
          Math.max(0, right),
        );
        body.y = here - glyph.height;
        body.vy = 0;
        body.vx = 0;
        return;
      }
      this.settle(body, glyph);
    });
    this.now += dt;
  }

  /** Simulate the fall up to `seconds`, never past the start of the return. */
  private advance(seconds: number): void {
    const target = Math.min(seconds, RETURN);
    if (target < this.now - 1e-9) this.reset();
    while (this.now + STEP <= target + 1e-9) this.step(STEP);
    if (seconds >= RETURN && this.landed === null) {
      this.landed = this.bodies.map((body) => ({
        x: body.x,
        y: body.y,
        angle: body.angle,
      }));
    }
  }

  /** Where every glyph is at `ms` milliseconds into the scene. */
  at(ms: number): Placement[] {
    const t = Number.isFinite(ms) && ms > 0 ? ms / 1000 : 0;
    this.advance(t);
    if (t < HOLD) {
      const shake = (t / HOLD) * 0.8;
      return this.glyphs.map((glyph, index) => ({
        x: glyph.x + Math.sin(t * 90 + index * 1.7) * shake,
        y: glyph.y + Math.cos(t * 80 + index * 2.3) * shake,
        angle: 0,
      }));
    }
    if (t < RETURN || this.landed === null) {
      return this.bodies.map((body) => ({
        x: body.x,
        y: body.y,
        angle: body.angle,
      }));
    }
    const landed = this.landed;
    return this.glyphs.map((glyph, index) => {
      const from = landed[index];
      const body = this.bodies[index];
      const u = easeInOutCubic((t - RETURN - body.wait) / FLIGHT);
      // A quadratic arc that rises above both ends.
      const lift =
        Math.min(from.y, glyph.y) - 60 - 0.15 * Math.abs(from.x - glyph.x);
      const mx = (from.x + glyph.x) / 2;
      const a = (1 - u) * (1 - u);
      const b = 2 * (1 - u) * u;
      const c = u * u;
      return {
        x: a * from.x + b * mx + c * glyph.x,
        y: a * from.y + b * lift + c * glyph.y,
        angle: from.angle * (1 - u),
      };
    });
  }
}
