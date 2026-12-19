/**
 * The geometry of the location plot, and the entry rules of its fields.
 *
 * Pure, so `node --test` runs it. The plot is equirectangular: longitude
 * across, latitude up, on the whole world or on the loaded route's box.
 */

import type { TrackPoint } from "@/hooks/route-trace";
import type { Bounds } from "@/types/geo";

/* -------------------------------------------------------------------------
 * The frame
 * ---------------------------------------------------------------------- */

export const PLOT_W = 320;
export const PLOT_H = 196;
const INSET = 14;
export const LEFT = INSET;
export const RIGHT = PLOT_W - INSET;
export const TOP = INSET;
export const BOTTOM = PLOT_H - INSET;

export interface LatLon {
  latitude: number;
  longitude: number;
}

export interface Extent {
  west: number;
  east: number;
  south: number;
  north: number;
}

export const WORLD: Extent = { west: -180, east: 180, south: -90, north: 90 };

/** The smallest span a frame shows, in degrees: about 170 m. */
const MIN_SPAN = 0.0015;

/** Space around the route, as a part of its span. */
const PAD = 0.14;

/**
 * The frame of the plot: the route's box, grown to hold each point in `also`
 * (the marker), then padded so nothing sits on the edge. The whole world when
 * no route is loaded.
 */
export function extentFor(
  bounds: Bounds | null | undefined,
  also: readonly (LatLon | null | undefined)[] = [],
): Extent {
  if (!bounds) return WORLD;
  let { west, east, south, north } = bounds;
  for (const point of also) {
    if (!point) continue;
    west = Math.min(west, point.longitude);
    east = Math.max(east, point.longitude);
    south = Math.min(south, point.latitude);
    north = Math.max(north, point.latitude);
  }
  const spanLon = Math.max(east - west, MIN_SPAN);
  const spanLat = Math.max(north - south, MIN_SPAN);
  const midLon = (west + east) / 2;
  const midLat = (south + north) / 2;
  return {
    west: midLon - (spanLon / 2) * (1 + 2 * PAD),
    east: midLon + (spanLon / 2) * (1 + 2 * PAD),
    south: midLat - (spanLat / 2) * (1 + 2 * PAD),
    north: midLat + (spanLat / 2) * (1 + 2 * PAD),
  };
}

/** Where a position falls on the plot, in SVG units. */
export function project(point: LatLon, extent: Extent): [number, number] {
  const spanLon = extent.east - extent.west || 1;
  const spanLat = extent.north - extent.south || 1;
  return [
    LEFT + ((point.longitude - extent.west) / spanLon) * (RIGHT - LEFT),
    BOTTOM - ((point.latitude - extent.south) / spanLat) * (BOTTOM - TOP),
  ];
}

/** The position under a point of the plot, held to the frame. */
export function unproject(x: number, y: number, extent: Extent): LatLon {
  const across = clamp((x - LEFT) / (RIGHT - LEFT), 0, 1);
  const up = clamp((BOTTOM - y) / (BOTTOM - TOP), 0, 1);
  return {
    latitude: clamp(extent.south + up * (extent.north - extent.south), -90, 90),
    longitude: clamp(
      extent.west + across * (extent.east - extent.west),
      -180,
      180,
    ),
  };
}

/**
 * An SVG path through the points, with at most about `limit` segments. A
 * point marked `jump` starts a new stroke and is always kept, so a seek never
 * draws a line across the map.
 */
export function pathFor(
  points: readonly (LatLon & { jump?: boolean })[],
  extent: Extent,
  limit = 400,
): string {
  if (points.length === 0) return "";
  const step = Math.max(1, Math.ceil(points.length / limit));
  const last = points.length - 1;
  let d = "";
  for (let i = 0; i <= last; i += 1) {
    const point = points[i];
    if (i % step !== 0 && i !== last && !point.jump) continue;
    const [x, y] = project(point, extent);
    d += `${i === 0 || point.jump ? "M" : "L"} ${x.toFixed(2)} ${y.toFixed(2)} `;
  }
  return d.trimEnd();
}

/* -------------------------------------------------------------------------
 * Picking a position with the keys
 * ---------------------------------------------------------------------- */

/** One arrow key press moves the target this part of the frame. */
const STEP = 1 / 40;
/** With Shift held. */
const LARGE_STEP = 1 / 8;

/**
 * The target after an arrow key, held to the frame; `null` for any other key.
 */
export function nudge(
  target: LatLon,
  key: string,
  extent: Extent,
  large: boolean,
): LatLon | null {
  const part = large ? LARGE_STEP : STEP;
  const lon = (extent.east - extent.west) * part;
  const lat = (extent.north - extent.south) * part;
  const moved =
    key === "ArrowLeft"
      ? { ...target, longitude: target.longitude - lon }
      : key === "ArrowRight"
        ? { ...target, longitude: target.longitude + lon }
        : key === "ArrowUp"
          ? { ...target, latitude: target.latitude + lat }
          : key === "ArrowDown"
            ? { ...target, latitude: target.latitude - lat }
            : null;
  if (!moved) return null;
  return {
    latitude: clamp(
      moved.latitude,
      Math.max(extent.south, -90),
      Math.min(extent.north, 90),
    ),
    longitude: clamp(
      moved.longitude,
      Math.max(extent.west, -180),
      Math.min(extent.east, 180),
    ),
  };
}

/** The middle of the frame, where a keyboard target starts with no marker. */
export function centre(extent: Extent): LatLon {
  return {
    latitude: (extent.south + extent.north) / 2,
    longitude: (extent.west + extent.east) / 2,
  };
}

/* -------------------------------------------------------------------------
 * The marker
 * ---------------------------------------------------------------------- */

/**
 * The marker's motion, as CSS custom properties for `.geo-marker`.
 *
 * A route fix that follows the one before glides in a straight line for one
 * tick (1 s divided by the speed), so the marker moves at the route's own
 * pace. A seek, a lap restart or a skip jumps. A pin set by hand keeps the
 * stylesheet's own settle. Only custom properties are set: the reduced-motion
 * rule in the stylesheet still turns the transition off.
 */
export function markerMotion(
  newest: TrackPoint | null,
  speedMultiplier: number,
): Record<string, string> {
  if (!newest) return {};
  if (newest.jump) return { "--geo-glide": "0ms" };
  const speed = Number.isFinite(speedMultiplier)
    ? clamp(speedMultiplier, 0.1, 10)
    : 1;
  return {
    "--geo-glide": `${Math.round(1000 / speed)}ms`,
    "--geo-ease": "linear",
  };
}

/**
 * A heading as a turn from the previous one, so the marker turns the short
 * way: from 350 to 10 degrees is +20, not -340.
 */
export function turnTo(previous: number, next: number): number {
  if (!Number.isFinite(next)) return previous;
  const delta = ((((next - previous) % 360) + 540) % 360) - 180;
  return previous + delta;
}

/* -------------------------------------------------------------------------
 * The position fields
 * ---------------------------------------------------------------------- */

/** What a number field holds. */
export type FieldValue =
  { kind: "empty" } | { kind: "number"; value: number } | { kind: "invalid" };

const NUMBER = /^[+-]?(\d+(\.\d*)?|\.\d+)([eE][+-]?\d+)?$/;

/**
 * Read a number field. Empty (or only spaces) is `empty`, never 0. A typed
 * minus sign (U+2212, as in the help text) counts as a minus.
 */
export function readNumber(text: string): FieldValue {
  const trimmed = text.trim().replace(/−/g, "-");
  if (trimmed.length === 0) return { kind: "empty" };
  if (!NUMBER.test(trimmed)) return { kind: "invalid" };
  const value = Number(trimmed);
  return Number.isFinite(value)
    ? { kind: "number", value }
    : { kind: "invalid" };
}

/** Why the position fields cannot be sent. Each is a locale key. */
export type FixProblem =
  | "latitudeMissing"
  | "latitudeInvalid"
  | "longitudeMissing"
  | "longitudeInvalid"
  | "altitudeInvalid";

export type FixEntry =
  | { ok: true; latitude: number; longitude: number; altitude: number | null }
  | { ok: false; problem: FixProblem };

/**
 * The position in the three fields. Latitude and longitude are required;
 * an empty altitude is sent as absent.
 */
export function readFix(
  latitude: string,
  longitude: string,
  altitude: string,
): FixEntry {
  const lat = readNumber(latitude);
  if (lat.kind === "empty") return { ok: false, problem: "latitudeMissing" };
  if (lat.kind === "invalid" || Math.abs(lat.value) > 90)
    return { ok: false, problem: "latitudeInvalid" };
  const lon = readNumber(longitude);
  if (lon.kind === "empty") return { ok: false, problem: "longitudeMissing" };
  if (lon.kind === "invalid" || Math.abs(lon.value) > 180)
    return { ok: false, problem: "longitudeInvalid" };
  const alt = readNumber(altitude);
  if (alt.kind === "invalid") return { ok: false, problem: "altitudeInvalid" };
  return {
    ok: true,
    latitude: lat.value,
    longitude: lon.value,
    altitude: alt.kind === "number" ? alt.value : null,
  };
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(Math.max(value, min), max);
}
