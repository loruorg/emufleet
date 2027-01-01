"use client";

import { useSyncExternalStore } from "react";

import { type LatLon, unitX, unitY } from "@/components/phones/map/view";

/**
 * The shapes of the map: countries, lakes and towns. They come with the app
 * and load when the first map opens, so looking at a place asks no server.
 */

/** Side of the square that the paths are drawn in. */
export const PATH_SIZE = 4096;

interface Country {
  /** ISO 3166-1, or null for land that no state has. */
  code: string | null;
  rings: Int32Array[];
  /** West, south, east, north, in steps of the grid. */
  box: [number, number, number, number];
}

export interface World {
  land: Path2D;
  lakes: Path2D;
  towns: Path2D;
  /** Steps of a degree. */
  grid: number;
  countries: Country[];
}

/** Numbers of `scripts/build-map.mjs`: seven bits a byte, the lowest first. */
class Reader {
  #at = 0;
  readonly #bytes: Uint8Array;

  constructor(base64: string) {
    const text = atob(base64);
    this.#bytes = Uint8Array.from(text, (letter) => letter.charCodeAt(0));
  }

  natural(): number {
    let value = 0;
    let weight = 1;
    for (;;) {
      const byte = this.#bytes[this.#at];
      this.#at += 1;
      value += (byte & 127) * weight;
      if (byte < 128) return value;
      weight *= 128;
    }
  }

  integer(): number {
    const value = this.natural();
    return value % 2 === 1 ? -(value + 1) / 2 : value / 2;
  }
}

function readShapes(base64: string): Country[] {
  const reader = new Reader(base64);
  return Array.from({ length: reader.natural() }, () => {
    const letters = [reader.natural(), reader.natural()];
    const box: Country["box"] = [Infinity, Infinity, -Infinity, -Infinity];
    const rings = Array.from({ length: reader.natural() }, () => {
      const ring = new Int32Array(reader.natural() * 2);
      let [x, y] = [0, 0];
      for (let at = 0; at < ring.length; at += 2) {
        x += reader.integer();
        y += reader.integer();
        ring[at] = x;
        ring[at + 1] = y;
        if (x < box[0]) box[0] = x;
        if (y < box[1]) box[1] = y;
        if (x > box[2]) box[2] = x;
        if (y > box[3]) box[3] = y;
      }
      return ring;
    });
    return {
      code: letters[0] === 0 ? null : String.fromCharCode(...letters),
      rings,
      box,
    };
  });
}

function pathOf(shapes: readonly Country[], grid: number): Path2D {
  const path = new Path2D();
  for (const { rings } of shapes) {
    for (const ring of rings) {
      for (let at = 0; at < ring.length; at += 2) {
        const x = unitX(ring[at] / grid) * PATH_SIZE;
        const y = unitY(ring[at + 1] / grid) * PATH_SIZE;
        if (at === 0) path.moveTo(x, y);
        else path.lineTo(x, y);
      }
      path.closePath();
    }
  }
  return path;
}

let world: World | null = null;
let isLoading = false;
const listeners = new Set<() => void>();

async function load() {
  const data = (await import("@/components/phones/map/data/world.json"))
    .default;
  const countries = readShapes(data.countries);
  world = {
    grid: data.grid,
    countries,
    land: pathOf(countries, data.grid),
    lakes: pathOf(readShapes(data.lakes), data.grid),
    towns: pathOf(readShapes(data.urban), data.grid),
  };
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  if (!isLoading) {
    isLoading = true;
    void load().catch((cause) => {
      // The next map tries again.
      isLoading = false;
      console.warn("The map did not load", cause);
    });
  }
  return () => {
    listeners.delete(listener);
  };
}

/** Null until the shapes are here. */
export function useWorld(): World | null {
  return useSyncExternalStore(
    subscribe,
    () => world,
    () => null,
  );
}

/** A ray to the east crosses the edge an odd number of times from inside. */
function isInside(ring: Int32Array, x: number, y: number): boolean {
  let inside = false;
  let before = ring.length - 2;
  for (let at = 0; at < ring.length; at += 2) {
    const [ax, ay] = [ring[at], ring[at + 1]];
    const [bx, by] = [ring[before], ring[before + 1]];
    if (ay > y !== by > y && x < ((bx - ax) * (y - ay)) / (by - ay) + ax)
      inside = !inside;
    before = at;
  }
  return inside;
}

/** The country under a point. Null on the sea. */
export function countryAt(shapes: World, point: LatLon): string | null {
  const x = point.longitude * shapes.grid;
  const y = point.latitude * shapes.grid;
  for (const { code, rings, box } of shapes.countries) {
    if (x < box[0] || x > box[2] || y < box[1] || y > box[3]) continue;
    const crossed = rings.filter((ring) => isInside(ring, x, y)).length;
    if (crossed % 2 === 1) return code;
  }
  return null;
}
