/**
 * The EmuFleet mark as a character mask: two offset rounded slabs with their
 * overlap cut out, the even-odd fill of `icons/logo-geometry.json`. The slab
 * numbers below are that file's; `mark.test.mjs` fails if the two drift.
 */

import { CELL_ASPECT } from "./kit.ts";

interface Slab {
  x: number;
  y: number;
  width: number;
  height: number;
  radius: number;
}

export const MARK_SLABS: readonly Slab[] = [
  { x: 5.5, y: 2, width: 13, height: 21, radius: 3.5 },
  { x: 13.5, y: 9, width: 13, height: 21, radius: 3.5 },
];

/** The box both slabs fill, in the mark's 32-unit space. */
const LEFT = 5.5;
const TOP = 2;
const WIDTH = 21;
const HEIGHT = 28;

function inSlab(slab: Slab, x: number, y: number): boolean {
  const right = slab.x + slab.width;
  const bottom = slab.y + slab.height;
  if (x < slab.x || x > right || y < slab.y || y > bottom) return false;
  const r = slab.radius;
  const cx = Math.min(Math.max(x, slab.x + r), right - r);
  const cy = Math.min(Math.max(y, slab.y + r), bottom - r);
  return (x - cx) ** 2 + (y - cy) ** 2 <= r * r;
}

/** Even-odd: inside exactly one slab. `x`, `y` in the mark's 32-unit space. */
export function inMark(x: number, y: number): boolean {
  let count = 0;
  for (const slab of MARK_SLABS) if (inSlab(slab, x, y)) count += 1;
  return count % 2 === 1;
}

/**
 * Normalised coordinates: `u`, `v` in [0, 1] across the mark's own box,
 * which is 21 wide and 28 tall.
 */
export function inMarkBox(u: number, v: number): boolean {
  return inMark(LEFT + u * WIDTH, TOP + v * HEIGHT);
}

export const MARK_RATIO = WIDTH / HEIGHT;

export interface MarkMask {
  /** Placement in grid cells. */
  x: number;
  y: number;
  width: number;
  height: number;
  /** 1 where a cell is inside, row by row over `width` x `height`. */
  cells: Uint8Array;
}

/**
 * Rasterise the mark `height` rows tall, centred on (`cx`, `cy`). A cell is
 * inside when most of its sample points are.
 */
export function markMask(cx: number, cy: number, height: number): MarkMask {
  const rows = Math.max(1, Math.round(height));
  const cols = Math.max(1, Math.round(rows * CELL_ASPECT * MARK_RATIO));
  const x = Math.round(cx - cols / 2);
  const y = Math.round(cy - rows / 2);
  const mask = new Uint8Array(cols * rows);
  const n = 3;
  for (let row = 0; row < rows; row += 1) {
    for (let col = 0; col < cols; col += 1) {
      let hits = 0;
      for (let sy = 0; sy < n; sy += 1) {
        for (let sx = 0; sx < n; sx += 1) {
          const u = (col + (sx + 0.5) / n) / cols;
          const v = (row + (sy + 0.5) / n) / rows;
          if (inMarkBox(u, v)) hits += 1;
        }
      }
      mask[row * cols + col] = hits * 2 > n * n ? 1 : 0;
    }
  }
  return { x, y, width: cols, height: rows, cells: mask };
}

export function maskAt(mask: MarkMask, gx: number, gy: number): boolean {
  const col = gx - mask.x;
  const row = gy - mask.y;
  if (col < 0 || row < 0 || col >= mask.width || row >= mask.height) {
    return false;
  }
  return mask.cells[row * mask.width + col] === 1;
}

/**
 * The outline character of a cell inside the mask, or null for an interior
 * cell. Rounded corners read as `.` above and `'` below.
 */
export function edgeChar(
  mask: MarkMask,
  gx: number,
  gy: number,
): string | null {
  if (!maskAt(mask, gx, gy)) return null;
  const up = maskAt(mask, gx, gy - 1);
  const down = maskAt(mask, gx, gy + 1);
  const left = maskAt(mask, gx - 1, gy);
  const right = maskAt(mask, gx + 1, gy);
  if (up && down && left && right) return null;
  if (!up && (!left || !right)) return ".";
  if (!down && (!left || !right)) return "'";
  if (!up || !down) return "-";
  return "|";
}

/** The mark as plain lines of text, for a console banner. */
export function markText(rows: number): string[] {
  const mask = markMask(0, 0, rows);
  const lines: string[] = [];
  for (let row = 0; row < mask.height; row += 1) {
    let text = "";
    for (let col = 0; col < mask.width; col += 1) {
      const gx = mask.x + col;
      const gy = mask.y + row;
      text += maskAt(mask, gx, gy) ? (edgeChar(mask, gx, gy) ?? ":") : " ";
    }
    lines.push(text.replace(/\s+$/, ""));
  }
  return lines;
}
