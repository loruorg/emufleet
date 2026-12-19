/**
 * Jelly Bean: beans of six flavours rain down, bounce once, roll off the
 * shoulders of the heap and pile up. Then the floor opens and the heap
 * drains from the bottom up.
 */

import {
  Grid,
  rng,
  type SceneDef,
  seconds,
  smoothstep,
  stepped,
  TONE,
} from "./kit.ts";

const FLAVOURS: readonly [string, number][] = [
  ["@", TONE.signal],
  ["%", TONE.ink],
  ["#", TONE.muted],
  ["*", TONE.ink],
  ["o", TONE.faint],
  ["=", TONE.muted],
];

const GRAVITY = 60;
const RAIN_UNTIL = 5.6;
const DRAIN = 6.9;
/** How long a hard landing shows the bean one row up. */
const HOP = 0.12;

interface Bean {
  x: number;
  y: number;
  vy: number;
  flavour: number;
  resting: boolean;
  /** When a hard landing happened, for the one-row hop. */
  hopAt: number;
  gone: boolean;
}

interface Heap {
  cols: number;
  rows: number;
  width: number;
  beans: Bean[];
  /** Index + 1 of the resting bean in each cell. */
  cells: Int32Array;
  random: () => number;
  owed: number;
  /** Beans to drop in all, so the heap fills about two fifths of the screen. */
  total: number;
  dropped: number;
  now: number;
}

function free(heap: Heap, x: number, y: number, self: number): boolean {
  if (x < 0 || x + heap.width > heap.cols) return false;
  if (y < 0) return true;
  if (y >= heap.rows) return false;
  for (let i = 0; i < heap.width; i += 1) {
    const owner = heap.cells[y * heap.cols + x + i];
    if (owner !== 0 && owner !== self + 1) return false;
  }
  return true;
}

function occupy(heap: Heap, bean: Bean, index: number, value: number): void {
  const y = Math.floor(bean.y);
  if (y < 0 || y >= heap.rows) return;
  for (let i = 0; i < heap.width; i += 1) {
    heap.cells[y * heap.cols + bean.x + i] = value === 0 ? 0 : index + 1;
  }
}

function step(heap: Heap, time: number, dt: number): void {
  heap.now = time + dt;
  if (heap.cols < 1 || heap.rows < 2) return;
  // A hole opens in the middle of the floor and widens.
  const hole =
    time >= DRAIN ? 1.5 + (time - DRAIN) ** 2 * heap.cols * 0.16 : -1;
  const middle = heap.cols / 2;
  const open = (x: number) => Math.abs(x + heap.width / 2 - middle) <= hole;

  if (time < RAIN_UNTIL) {
    // The rate ramps up, and is sized so the rain delivers `total` beans.
    const rate = heap.total / (RAIN_UNTIL - 1.2);
    heap.owed += rate * (0.25 + 0.75 * smoothstep(0, 2.4, time)) * dt;
    while (heap.owed >= 1 && heap.dropped < heap.total) {
      heap.owed -= 1;
      heap.dropped += 1;
      heap.beans.push({
        x: Math.floor(heap.random() * (heap.cols - heap.width + 1)),
        y: -1 - heap.random() * 2,
        vy: 2 + heap.random() * 6,
        flavour: Math.floor(heap.random() * FLAVOURS.length),
        resting: false,
        hopAt: -1,
        gone: false,
      });
    }
  }

  const order = heap.beans
    .map((_, index) => index)
    .sort((a, b) => heap.beans[b].y - heap.beans[a].y);
  const blocked = (x: number, y: number, self: number) =>
    y >= heap.rows ? y === heap.rows && !open(x) : !free(heap, x, y, self);

  for (const index of order) {
    const bean = heap.beans[index];
    if (bean.gone) continue;
    if (bean.resting) {
      const row = Math.floor(bean.y);
      if (blocked(bean.x, row + 1, index)) {
        // A bean held only at one end tips off toward the other end.
        if (heap.width === 3 && row + 1 < heap.rows) {
          const under = (i: number) =>
            heap.cells[(row + 1) * heap.cols + bean.x + i] !== 0;
          const [left, mid, right] = [under(0), under(1), under(2)];
          if (!mid && !(left && right)) {
            const side = left ? 1 : -1;
            if (free(heap, bean.x + side, row, index)) {
              occupy(heap, bean, index, 0);
              bean.x += side;
              occupy(heap, bean, index, 1);
            }
            continue;
          }
        }
        // A bean on the edge of a drop sometimes tumbles over it, so a
        // heap slumps instead of standing as a wall.
        if (heap.random() > 0.15) continue;
        const dir = heap.random() < 0.5 ? -1 : 1;
        const hop = heap.width;
        const side = [dir, -dir].find(
          (s) =>
            free(heap, bean.x + s * hop, row, index) &&
            !blocked(bean.x + s * hop, row + 1, index) &&
            !blocked(bean.x + s * hop, row + 2, index),
        );
        if (side === undefined) continue;
        occupy(heap, bean, index, 0);
        bean.x += side * hop;
        bean.resting = false;
        bean.vy = 0;
        occupy(heap, bean, index, 1);
        continue;
      }
      bean.resting = false;
      bean.vy = 0;
    }
    // A moving bean holds its cells too, so no two beans ever overlap.
    occupy(heap, bean, index, 0);
    bean.vy = Math.min(bean.vy + GRAVITY * dt, 45);
    const target = bean.y + bean.vy * dt;
    let row = Math.floor(bean.y);
    let landed = false;
    while (row < Math.floor(target)) {
      const next = row + 1;
      if (!blocked(bean.x, next, index)) {
        row = next;
        continue;
      }
      // Roll off a shoulder when the cell beside and below is open.
      const dir = heap.random() < 0.5 ? -1 : 1;
      const sides = [dir, -dir];
      const roll = sides.find(
        (side) =>
          !blocked(bean.x + side, next, index) &&
          free(heap, bean.x + side, row, index),
      );
      if (roll !== undefined) {
        bean.x += roll;
        row = next;
        bean.vy *= 0.6;
        continue;
      }
      landed = true;
      break;
    }
    if (!landed) {
      bean.y = Math.min(Math.max(target, bean.y), row + 0.999);
      if (bean.y >= heap.rows + 1) bean.gone = true;
      else occupy(heap, bean, index, 1);
      continue;
    }
    if (bean.vy > 16) bean.hopAt = time;
    bean.y = row;
    bean.vy = 0;
    bean.resting = true;
    occupy(heap, bean, index, 1);
  }
}

export const jellybean: SceneDef = {
  duration: 11_000,
  still: 6500,
  create(seed) {
    const heap = stepped<Heap>(
      (cols, rows) => ({
        cols,
        rows,
        width: cols >= 8 ? 3 : 1,
        beans: [],
        cells: new Int32Array(cols * rows),
        random: rng(seed),
        owed: 0,
        total: Math.round((cols * rows * 0.4) / (cols >= 8 ? 3 : 1)),
        dropped: 0,
        now: 0,
      }),
      step,
    );
    return (ms, cols, rows) => {
      const grid = new Grid(cols, rows);
      const state = heap(seconds(ms), grid.cols, grid.rows);
      for (const bean of state.beans) {
        if (bean.gone) continue;
        const [char, tone] = FLAVOURS[bean.flavour];
        const hop =
          bean.resting &&
          state.now - bean.hopAt < HOP &&
          grid.char(bean.x, Math.floor(bean.y) - 1) === " ";
        const y = Math.floor(bean.y) - (hop ? 1 : 0);
        if (state.width === 1) {
          grid.set(bean.x, y, char, tone);
        } else {
          grid.set(bean.x, y, "(", tone);
          grid.set(bean.x + 1, y, char, tone);
          grid.set(bean.x + 2, y, ")", tone);
        }
        if (
          !bean.resting &&
          bean.vy > 14 &&
          grid.char(bean.x + 1, y - 1) === " "
        ) {
          grid.set(bean.x + (state.width === 1 ? 0 : 1), y - 1, "'", TONE.dim);
        }
      }
      return grid.frame();
    };
  },
};
