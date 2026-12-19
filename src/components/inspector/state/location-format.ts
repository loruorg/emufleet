/**
 * How the location section writes positions and distances. The words for the
 * four directions come from the locale.
 */

import type { TFunction } from "i18next";

import { NO_VALUE } from "@/lib/format";

import type { LatLon } from "./location-geometry";

export function formatDistance(metres: number): string {
  if (!Number.isFinite(metres)) return NO_VALUE;
  if (metres < 1000) return `${Math.round(metres)} m`;
  return `${(metres / 1000).toFixed(2)} km`;
}

/** `51.5072° N`: the size of the angle and the side it is on. */
export function formatDegrees(
  value: number,
  positive: string,
  negative: string,
): string {
  if (!Number.isFinite(value)) return NO_VALUE;
  const suffix = value >= 0 ? positive : negative;
  return `${Math.abs(value).toFixed(4)}° ${suffix}`;
}

export function formatLatitude(value: number, t: TFunction): string {
  return formatDegrees(
    value,
    t("deviceState.location.north"),
    t("deviceState.location.south"),
  );
}

export function formatLongitude(value: number, t: TFunction): string {
  return formatDegrees(
    value,
    t("deviceState.location.east"),
    t("deviceState.location.west"),
  );
}

/** `51.5072° N, 0.1276° W`. */
export function formatPosition(point: LatLon, t: TFunction): string {
  return `${formatLatitude(point.latitude, t)}, ${formatLongitude(point.longitude, t)}`;
}
