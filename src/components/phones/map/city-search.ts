/**
 * Pure rules for the list of cities: reading it, finding a name in it, and
 * naming a point of the map.
 */

import { distance, type LatLon } from "./view.ts";

export interface City extends LatLon {
  name: string;
  /** ISO 3166-1, two big letters. */
  country: string;
  /** The state or province. Empty when there is none. */
  region: string;
  timeZone: string;
  /** In thousands. */
  people: number;
  /** Its names without accents, its own first. */
  keys: string[];
}

export interface CityFile {
  grid: number;
  countries: string[];
  regions: string[];
  zones: string[];
  rows: string;
}

const SPECIAL: Record<string, string> = {
  ß: "ss",
  ø: "o",
  đ: "d",
  ł: "l",
  æ: "ae",
  œ: "oe",
  ı: "i",
  þ: "th",
  ð: "d",
  "’": "'",
  "-": " ",
};

/** A name as somebody types it: small letters, no accents. */
export function fold(name: string): string {
  return name
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .toLowerCase()
    .replace(/[ßøđłæœıþð’-]/g, (letter) => SPECIAL[letter] ?? letter)
    .replace(/\s+/g, " ")
    .trim();
}

/** The largest city first. */
export function readCities(file: CityFile): City[] {
  return file.rows.split("\n").map((row) => {
    const [name, country, region, zone, latitude, longitude, people, others] =
      row.split("|");
    return {
      name,
      country: file.countries[Number(country)],
      region: file.regions[Number(region)],
      timeZone: file.zones[Number(zone)],
      latitude: Number(latitude) / file.grid,
      longitude: Number(longitude) / file.grid,
      people: Number(people),
      keys: [name, ...(others ? others.split(",") : [])].map(fold),
    };
  });
}

/**
 * How far a name is from what was typed: 0 is the whole name. A beginning is
 * further, a later word further still, and another language further than the
 * city's own name. Null when it is not in there.
 */
function farness([own, ...others]: readonly string[], text: string) {
  if (own === text) return 0;
  if (others.includes(text)) return 0.2;
  if (own.startsWith(text)) return 1;
  if (own.includes(` ${text}`)) return 1.6;
  return others.some((key) => key.startsWith(text)) ? 2 : null;
}

/** Ten times as many people bring a city this much nearer. */
const SIZE = 0.6;

/**
 * Cities for what somebody types. `Paris, Texas` asks for a region or a
 * country after the comma.
 */
export function findCities(
  cities: readonly City[],
  text: string,
  nameOfCountry: (code: string) => string,
  limit = 8,
): City[] {
  const [first = "", ...rest] = text.split(",").map(fold);
  const area = rest.filter(Boolean).join(" ");
  if (first.length === 0) return [];
  const found: { city: City; score: number }[] = [];
  for (const city of cities) {
    const far = farness(city.keys, first);
    if (far === null) continue;
    if (
      area &&
      !fold(city.region).startsWith(area) &&
      !fold(nameOfCountry(city.country)).startsWith(area) &&
      city.country.toLowerCase() !== area
    )
      continue;
    found.push({ city, score: far - Math.log10(city.people + 1) * SIZE });
  }
  return found
    .sort((a, b) => a.score - b.score)
    .slice(0, limit)
    .map(({ city }) => city);
}

/** A city reaches about this far from its middle, in kilometers. */
const reach = (city: City) => Math.max(4, Math.sqrt(city.people) * 0.55);
/** From here on a place has no name but that of its country. */
const FAR = 120;

/** The city that a point is in, or the nearest one. */
export function cityAt(
  cities: readonly City[],
  point: LatLon,
): { city: City; isNear: boolean } | null {
  let best: { city: City; score: number; away: number } | null = null;
  for (const city of cities) {
    if (Math.abs(city.latitude - point.latitude) > 1.2) continue;
    const away = distance(city, point);
    if (away > FAR) continue;
    const score = away / reach(city);
    if (!best || score < best.score) best = { city, score, away };
  }
  return best && { city: best.city, isNear: best.score > 1 };
}
