/**
 * Display formatting for the data face.
 *
 * Everything here is rendered in `--font-data` (Tabular, a true monospace), so
 * the widths are fixed and a changing value never reflows the row it sits in.
 *
 * This is the ONLY place a byte count, a duration, a date or a clock is turned
 * into text. A second formatter somewhere else is how two rows in the same
 * column end up disagreeing about what `6.4 GB` looks like.
 */

const KIB = 1024;

/**
 * What an instrument shows when there is no reading.
 *
 * Two hyphens, the way a gauge blanks: never an em dash, and never an empty
 * cell, which reads as a layout bug rather than as an absent value.
 */
export const NO_VALUE = "--";

/** Format a byte count, e.g. `6.40 GB`. Fixed decimals so the width is stable. */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return NO_VALUE;
  if (bytes < KIB) return `${Math.round(bytes)} B`;
  if (bytes < KIB ** 2) return `${(bytes / KIB).toFixed(1)} KB`;
  if (bytes < KIB ** 3) return `${(bytes / KIB ** 2).toFixed(1)} MB`;
  return `${(bytes / KIB ** 3).toFixed(2)} GB`;
}

/** A transfer rate, e.g. `18.4 MB/s`. */
export function formatRate(bytesPerSecond: number): string {
  if (!Number.isFinite(bytesPerSecond) || bytesPerSecond <= 0) return NO_VALUE;
  return `${formatBytes(bytesPerSecond)}/s`;
}

/** A whole percentage with a fixed width, e.g. ` 7%`, `100%`. */
export function formatPercent(fraction: number): string {
  if (!Number.isFinite(fraction)) return NO_VALUE;
  const pct = Math.round(Math.max(0, Math.min(1, fraction)) * 100);
  return `${String(pct).padStart(3, " ")}%`;
}

/** `mm:ss` for a short span, `h:mm:ss` past an hour. */
export function formatElapsed(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return "0:00";
  const total = Math.floor(ms / 1000);
  const s = total % 60;
  const m = Math.floor(total / 60) % 60;
  const h = Math.floor(total / 3600);
  const ss = String(s).padStart(2, "0");
  if (h > 0) return `${h}:${String(m).padStart(2, "0")}:${ss}`;
  return `${m}:${ss}`;
}

const MONTHS = [
  "Jan",
  "Feb",
  "Mar",
  "Apr",
  "May",
  "Jun",
  "Jul",
  "Aug",
  "Sep",
  "Oct",
  "Nov",
  "Dec",
] as const;

function toDate(value: Date | number | string | null | undefined): Date | null {
  if (value === null || value === undefined) return null;
  const date =
    value instanceof Date
      ? value
      : new Date(typeof value === "string" ? Date.parse(value) : value);
  return Number.isNaN(date.getTime()) ? null : date;
}

const pad = (n: number, width = 2) => String(n).padStart(width, "0");

/** A wall clock without the milliseconds: `14:22:07`. */
export function formatClock(
  value: Date | number | string | null | undefined,
): string {
  const date = toDate(value);
  if (!date) return NO_VALUE;
  return `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

/**
 * `24 Aug 14:22` — compact, unambiguous, stable in width, and built without
 * `toLocaleString`, whose output differs between a prerender and the browser.
 */
export function formatDate(
  value: Date | number | string | null | undefined,
): string {
  const date = toDate(value);
  if (!date) return NO_VALUE;
  return `${pad(date.getDate())} ${MONTHS[date.getMonth()]} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

/** True on macOS, where the command key is the shortcut modifier. */
export function isMacPlatform(): boolean {
  return typeof navigator !== "undefined" && /Mac/.test(navigator.userAgent);
}

/** A key chord as the platform writes it: `⌘K` on macOS, `Ctrl+K` elsewhere. */
export function shortcutLabel(key: string, mac = isMacPlatform()): string {
  return mac ? `⌘${key.toUpperCase()}` : `Ctrl+${key.toUpperCase()}`;
}
