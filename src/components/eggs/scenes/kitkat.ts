/**
 * KitKat: a four-finger bar drops in, flexes, and snaps in two along a
 * groove; later one more finger breaks off. Each piece turns about the foot
 * of its break, and crumbs burst from the crack, bounce and pile on the floor.
 */

import {
  CELL_ASPECT,
  clamp,
  easeOutBack,
  easeOutCubic,
  Grid,
  rng,
  type SceneDef,
  seconds,
  smoothstep,
  stepped,
  TONE,
} from "./kit.ts";

const FINGERS = 4;
const SNAP_ONE = 2.3;
const SNAP_TWO = 5.1;
const CRUMB_CHARS = ".,'`:;o";
const GRAVITY = 34;

interface Layout {
  fw: number;
  length: number;
  width: number;
  bx: number;
  by: number;
}

function layout(cols: number, rows: number): Layout {
  const fw = Math.max(3, Math.min(12, Math.floor((cols * 0.7 - 3) / FINGERS)));
  const width = fw * FINGERS + FINGERS - 1;
  const length = Math.max(
    4,
    Math.min(Math.floor(rows * 0.5), Math.round((fw * 3.4) / CELL_ASPECT)),
  );
  return {
    fw,
    length,
    width,
    bx: Math.floor((cols - width) / 2),
    by: Math.floor(rows * 0.36 - length / 2),
  };
}

interface Piece {
  /** First and last finger of the piece. */
  from: number;
  to: number;
  /** Still joined to the next piece, so the groove after it is drawn. */
  joined: boolean;
  /** Turn in radians about the pivot, in bar coordinates. */
  angle: number;
  px: number;
  py: number;
  tx: number;
  ty: number;
}

function pieces(t: number, bar: Layout): Piece[] {
  const groove = (finger: number) => finger * (bar.fw + 1) - 0.5;
  const flex =
    t < SNAP_ONE ? 0.035 * smoothstep(SNAP_ONE - 0.6, SNAP_ONE, t) : 0;
  const shiver =
    t < SNAP_ONE
      ? 0.012 * Math.sin(t * 70) * smoothstep(SNAP_ONE - 0.4, SNAP_ONE, t)
      : 0;
  const one = t < SNAP_ONE ? 0 : easeOutBack((t - SNAP_ONE) / 0.4, 2.2);
  const two = t < SNAP_TWO ? 0 : easeOutBack((t - SNAP_TWO) / 0.4, 2.2);
  const middle = groove(2);
  const last = groove(3);
  return [
    {
      from: 0,
      to: 1,
      joined: t < SNAP_ONE,
      angle: flex + shiver - 0.16 * one,
      px: middle,
      py: bar.length,
      tx: -2.5 * one,
      ty: 0.6 * one,
    },
    {
      from: 2,
      to: 2,
      joined: t < SNAP_TWO,
      angle: -flex - shiver + 0.16 * one - 0.06 * two,
      px: middle,
      py: bar.length,
      tx: 2.5 * one - 0.8 * two,
      ty: 0.6 * one,
    },
    {
      from: 3,
      to: 3,
      joined: false,
      angle: -flex - shiver + 0.16 * one + 0.26 * two,
      px: two > 0 ? last : middle,
      py: bar.length,
      tx: 2.5 * one + 3 * two,
      ty: 0.6 * one + 0.8 * two,
    },
  ];
}

/** The character of one cell of a finger, in its own coordinates. */
function fingerCell(
  u: number,
  v: number,
  fw: number,
  length: number,
  sheen: number,
): [string, number] {
  const right = fw - 1;
  const bottom = length - 1;
  if (v === 0) return [u === 0 || u === right ? "." : "-", TONE.ink];
  if (v === bottom) return [u === 0 || u === right ? "'" : "-", TONE.muted];
  if (u === 0) return ["|", TONE.ink];
  if (u === right) return ["|", TONE.faint];
  // Bevel: lit along the top and left, in shade along the bottom and right.
  if (v === 1 || u === 1) return ["%", TONE.ink];
  if (v === bottom - 1 || u === right - 1) return [":", TONE.faint];
  const along = (u + v * CELL_ASPECT) / (fw + length * CELL_ASPECT);
  if (Math.abs(along - sheen) < 0.06) return ["=", TONE.signal];
  return ["#", TONE.muted];
}

interface Crumb {
  x: number;
  y: number;
  vx: number;
  vy: number;
  char: string;
  tone: number;
  resting: boolean;
}

interface World {
  crumbs: Crumb[];
  pile: Int16Array;
  random: () => number;
  floor: number;
  spawned: number;
  cols: number;
  rows: number;
}

export const kitkat: SceneDef = {
  duration: 8600,
  still: 6400,
  create(seed) {
    const burst = (
      state: World,
      x: number,
      y0: number,
      y1: number,
      count: number,
    ) => {
      const r = state.random;
      for (let i = 0; i < count; i += 1) {
        state.crumbs.push({
          x: x + (r() - 0.5) * 2,
          y: y0 + r() * (y1 - y0),
          vx: (r() - 0.5) * 26,
          vy: -4 - r() * 12,
          char: CRUMB_CHARS[Math.floor(r() * CRUMB_CHARS.length)],
          tone: r() < 0.3 ? TONE.ink : r() < 0.6 ? TONE.muted : TONE.faint,
          resting: false,
        });
      }
    };

    const world = stepped<World>(
      (cols, rows) => ({
        crumbs: [],
        pile: new Int16Array(Math.max(cols, 1)),
        random: rng(seed),
        floor: rows - 1,
        spawned: 0,
        cols,
        rows,
      }),
      (state, time, dt) => {
        // Each snap throws its crumbs from the crack on the step it happens.
        const snaps = [SNAP_ONE, SNAP_TWO].filter(
          (at) => time + dt > at,
        ).length;
        while (state.spawned < snaps) {
          const bar = layout(state.cols, state.rows);
          const finger = state.spawned === 0 ? 2 : 3;
          const x = bar.bx + finger * (bar.fw + 1) - 0.5;
          burst(
            state,
            x,
            bar.by,
            bar.by + bar.length,
            state.spawned === 0 ? 34 : 22,
          );
          state.spawned += 1;
        }
        for (const crumb of state.crumbs) {
          if (crumb.resting) continue;
          crumb.vy += GRAVITY * dt;
          crumb.x += crumb.vx * dt;
          crumb.y += crumb.vy * dt;
          const column = Math.floor(crumb.x);
          if (column < 0 || column >= state.pile.length) {
            crumb.vx = -crumb.vx * 0.5;
            crumb.x = clamp(crumb.x, 0, state.pile.length - 0.01);
            continue;
          }
          const ground = state.floor - state.pile[column];
          if (crumb.y >= ground && crumb.vy > 0) {
            crumb.y = ground;
            if (crumb.vy > 7) {
              crumb.vy = -crumb.vy * 0.36;
              crumb.vx *= 0.6;
            } else {
              crumb.resting = true;
              state.pile[column] += 1;
            }
          }
        }
      },
    );

    return (ms, cols, rows) => {
      const grid = new Grid(cols, rows);
      const t = seconds(ms);
      if (grid.cols === 0 || grid.rows === 0) return grid.frame();
      const bar = layout(grid.cols, grid.rows);
      const drop = easeOutBack(t / 0.9, 1.4);
      const by = bar.by - (1 - drop) * (bar.by + bar.length + 2);
      const sheen = smoothstep(0.7, 1.8, t) * 1.4 - 0.2;
      const list = pieces(t, bar);

      const state = world(t, grid.cols, grid.rows);

      for (let y = 0; y < grid.rows; y += 1) {
        for (let x = 0; x < grid.cols; x += 1) {
          for (const piece of list) {
            const qx = x + 0.5 - bar.bx - piece.tx;
            const qy = y + 0.5 - by - piece.ty;
            const dx = qx - piece.px;
            const dy = (qy - piece.py) * CELL_ASPECT;
            const c = Math.cos(-piece.angle);
            const s = Math.sin(-piece.angle);
            const lx = piece.px + dx * c - dy * s;
            const ly = piece.py + (dx * s + dy * c) / CELL_ASPECT;
            if (ly < 0 || ly >= bar.length) continue;
            const left = piece.from * (bar.fw + 1);
            const right =
              piece.to * (bar.fw + 1) + bar.fw + (piece.joined ? 1 : 0);
            if (lx < left || lx >= right) continue;
            const within = Math.floor(lx - left);
            const finger = Math.floor(within / (bar.fw + 1));
            const u = within - finger * (bar.fw + 1);
            const v = Math.floor(ly);
            if (u === bar.fw) {
              // The groove between two fingers that are still joined.
              grid.set(x, y, v === bar.length - 1 ? "_" : ":", TONE.dim);
              break;
            }
            const [char, tone] = fingerCell(u, v, bar.fw, bar.length, sheen);
            grid.set(x, y, char, tone);
            break;
          }
        }
      }

      // A ring of dust where the bar cracks.
      for (const at of [SNAP_ONE, SNAP_TWO]) {
        const age = t - at;
        if (age < 0 || age > 0.35) continue;
        const finger = at === SNAP_ONE ? 2 : 3;
        const cx = bar.bx + finger * (bar.fw + 1) - 0.5;
        const cy = bar.by + bar.length / 2;
        const radius = 2 + easeOutCubic(age / 0.35) * bar.length * 1.4;
        for (let i = 0; i < 48; i += 1) {
          const angle = (i / 48) * Math.PI * 2;
          const x = cx + Math.cos(angle) * radius;
          const y = cy + (Math.sin(angle) * radius) / CELL_ASPECT;
          if (grid.char(Math.floor(x), Math.floor(y)) === " ") {
            grid.set(
              x,
              y,
              age < 0.18 ? "*" : ".",
              age < 0.18 ? TONE.ink : TONE.faint,
            );
          }
        }
      }

      for (const crumb of state.crumbs) {
        grid.set(crumb.x, crumb.y, crumb.char, crumb.tone);
      }
      return grid.frame();
    };
  },
};
