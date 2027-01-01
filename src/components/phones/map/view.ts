/**
 * Pure rules for the map: where a point of the earth is on the screen, and
 * what a drag, a wheel and a search do to the view. Web Mercator.
 */

export interface LatLon {
  latitude: number;
  longitude: number;
}

/** The middle of the map and how close it is: one step doubles the size. */
export interface View extends LatLon {
  zoom: number;
}

export interface Size {
  width: number;
  height: number;
}

/** Pixels of the whole earth at zoom 0. */
const TILE = 256;
export const MIN_ZOOM = 0;
/** A street block is about 100 pixels wide. The shapes end long before. */
export const MAX_ZOOM = 14;
/** Mercator ends here: the map is a square. */
const MAX_LATITUDE = 85.05;

const clamp = (value: number, low: number, high: number) =>
  Math.min(high, Math.max(low, value));

/** A longitude between -180 and 180. */
export function wrap(longitude: number): number {
  return ((((longitude + 180) % 360) + 360) % 360) - 180;
}

/** 0 to 1 from the date line to the east. */
export const unitX = (longitude: number) => (longitude + 180) / 360;

/** 0 to 1 from the north to the south. */
export function unitY(latitude: number): number {
  const sine = Math.sin(
    (clamp(latitude, -MAX_LATITUDE, MAX_LATITUDE) * Math.PI) / 180,
  );
  return 0.5 - Math.log((1 + sine) / (1 - sine)) / (4 * Math.PI);
}

const latitudeAt = (y: number) =>
  (Math.atan(Math.sinh(Math.PI * (1 - 2 * y))) * 180) / Math.PI;

/** Pixels of the whole earth in this view. */
export const worldSize = (zoom: number) => TILE * 2 ** zoom;

/** Where a point is, in pixels from the corner. The nearest copy of it. */
export function toScreen(
  point: LatLon,
  view: View,
  size: Size,
): { x: number; y: number } {
  const world = worldSize(view.zoom);
  let dx = unitX(point.longitude) - unitX(view.longitude);
  dx -= Math.round(dx);
  return {
    x: size.width / 2 + dx * world,
    y: size.height / 2 + (unitY(point.latitude) - unitY(view.latitude)) * world,
  };
}

/** The point of the earth under a pixel. */
export function toEarth(
  at: { x: number; y: number },
  view: View,
  size: Size,
): LatLon {
  const world = worldSize(view.zoom);
  const x = unitX(view.longitude) + (at.x - size.width / 2) / world;
  const y = unitY(view.latitude) + (at.y - size.height / 2) / world;
  return {
    latitude: latitudeAt(clamp(y, 0, 1)),
    longitude: wrap(x * 360 - 180),
  };
}

/** The view after a limit: no gap above the north or below the south. */
export function settle(view: View, size: Size): View {
  const least = Math.log2(Math.max(size.height, 1) / TILE);
  const zoom = clamp(view.zoom, Math.max(MIN_ZOOM, least), MAX_ZOOM);
  const half = size.height / 2 / worldSize(zoom);
  const y = clamp(
    unitY(view.latitude),
    Math.min(half, 0.5),
    Math.max(1 - half, 0.5),
  );
  return {
    latitude: latitudeAt(y),
    longitude: wrap(view.longitude),
    zoom,
  };
}

/** The map follows the finger. */
export function pan(view: View, dx: number, dy: number, size: Size): View {
  const world = worldSize(view.zoom);
  return settle(
    {
      zoom: view.zoom,
      longitude: view.longitude - (dx / world) * 360,
      latitude: latitudeAt(clamp(unitY(view.latitude) - dy / world, 0, 1)),
    },
    size,
  );
}

/** Closer or further, and the point under the finger stays there. */
export function zoomAt(
  view: View,
  steps: number,
  at: { x: number; y: number },
  size: Size,
): View {
  const fixed = toEarth(at, view, size);
  const closer = settle({ ...view, zoom: view.zoom + steps }, size);
  const moved = toScreen(fixed, closer, size);
  return pan(closer, at.x - moved.x, at.y - moved.y, size);
}

/** A view that holds every point, with air around them. */
export function fit(points: readonly LatLon[], size: Size): View | null {
  if (points.length === 0) return null;
  const first = unitX(points[0].longitude);
  let [west, east, north, south] = [first, first, 1, 0];
  for (const point of points) {
    let x = unitX(point.longitude);
    x -= Math.round(x - first);
    const y = unitY(point.latitude);
    west = Math.min(west, x);
    east = Math.max(east, x);
    north = Math.min(north, y);
    south = Math.max(south, y);
  }
  const room = 0.7;
  const zoom = Math.log2(
    Math.min(
      (size.width * room) / Math.max((east - west) * TILE, 1e-9),
      (size.height * room) / Math.max((south - north) * TILE, 1e-9),
    ),
  );
  return settle(
    {
      longitude: wrap(((west + east) / 2) * 360 - 180),
      latitude: latitudeAt((north + south) / 2),
      zoom: Math.min(zoom, 13),
    },
    size,
  );
}

/** Kilometers on the ground. */
export function distance(a: LatLon, b: LatLon): number {
  const rad = Math.PI / 180;
  const [la, lb] = [a.latitude * rad, b.latitude * rad];
  const h =
    Math.sin((lb - la) / 2) ** 2 +
    Math.cos(la) *
      Math.cos(lb) *
      Math.sin(((b.longitude - a.longitude) * rad) / 2) ** 2;
  return 2 * 6371 * Math.asin(Math.min(1, Math.sqrt(h)));
}

const SCALES = [
  0.05, 0.1, 0.2, 0.5, 1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000,
];

/** The bar that tells how large things are: kilometers and pixels. */
export function scaleBar(view: View): { kilometers: number; width: number } {
  const pixel =
    (40075 * Math.cos((view.latitude * Math.PI) / 180)) / worldSize(view.zoom);
  const kilometers = SCALES.findLast((step) => step / pixel <= 88) ?? SCALES[0];
  return { kilometers, width: kilometers / pixel };
}
