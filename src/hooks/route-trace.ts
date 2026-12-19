/**
 * The live track of a route: the positions the device was actually sent, on
 * this lap of the loaded route.
 *
 * Pure, so `node --test` runs it. The store that keeps one trace for each
 * device is in `use-device-state.ts`.
 */

import type { RouteProgress } from "@/types/geo";

/** Most points a trace keeps: 20 minutes at 1x. Older points drop off. */
export const TRACE_LIMIT = 1200;

/** One position on a trace. */
export interface TrackPoint {
  latitude: number;
  longitude: number;
  /**
   * True when this fix does not follow the one before it: the first fix of a
   * lap, a seek, or samples skipped by a late engine. The drawn line breaks
   * here, and the marker does not glide to it.
   */
  jump: boolean;
}

export interface RouteTrace {
  /** The route the points belong to. Null for an empty trace. */
  routeId: number | null;
  /** Oldest first. */
  points: TrackPoint[];
  /** The newest delivered fix: the marker's position, heading and speed. */
  last: RouteProgress | null;
  /** When `last` arrived, in ms since the epoch, to compare with a LastFix. */
  lastAt: number;
  /** The newest delivery failure. The next delivered fix clears it. */
  error: string | null;
}

export const EMPTY_TRACE: RouteTrace = {
  routeId: null,
  points: [],
  last: null,
  lastAt: 0,
  error: null,
};

/**
 * The trace after one progress event.
 *
 * A fix that was not delivered adds no point: the trace shows where the
 * device went. A new route, a new lap or sample 0 starts a new trace. An
 * event for the sample already shown (a state change) moves nothing.
 */
export function nextTrace(
  previous: RouteTrace,
  progress: RouteProgress,
  now: number,
): RouteTrace {
  if (progress.error !== null) return { ...previous, error: progress.error };

  const last = previous.routeId === progress.routeId ? previous.last : null;
  const sameLap =
    last !== null && last.lap === progress.lap && progress.index !== 0;
  if (sameLap && progress.index === last.index) {
    return { ...previous, last: progress, lastAt: now, error: null };
  }

  const points = !sameLap
    ? []
    : previous.points.slice(
        Math.max(0, previous.points.length - TRACE_LIMIT + 1),
      );
  points.push({
    latitude: progress.latitude,
    longitude: progress.longitude,
    jump: !sameLap || progress.index !== last.index + 1,
  });
  return {
    routeId: progress.routeId,
    points,
    last: progress,
    lastAt: now,
    error: null,
  };
}
