#!/usr/bin/env node
/**
 * Make the map and the list of cities that the app carries, so that choosing a
 * place asks no server.
 *
 *   node scripts/build-map.mjs <work-dir>
 *
 * Downloads the sources to `<work-dir>` (about 60 MB, kept for the next run),
 * simplifies the shapes with mapshaper and writes `world.json` and
 * `cities.json` to `src/components/phones/map/data/`.
 *
 * Shapes and the names of large cities in other languages: Natural Earth, public
 * domain. Cities: GeoNames, CC BY 4.0 (see THIRD_PARTY_NOTICES.md).
 */

import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const out = path.join(root, "src/components/phones/map/data");

const NATURAL_EARTH =
  "https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson";
const GEONAMES = "https://download.geonames.org/export/dump";
const SOURCES = {
  "countries.topo.json":
    "https://cdn.jsdelivr.net/npm/world-atlas@2/countries-10m.json",
  "lakes.geojson": `${NATURAL_EARTH}/ne_10m_lakes.geojson`,
  "urban.geojson": `${NATURAL_EARTH}/ne_10m_urban_areas.geojson`,
  "places.geojson": `${NATURAL_EARTH}/ne_10m_populated_places.geojson`,
  "cities15000.zip": `${GEONAMES}/cities15000.zip`,
  "countryInfo.txt": `${GEONAMES}/countryInfo.txt`,
  "admin1.txt": `${GEONAMES}/admin1CodesASCII.txt`,
};
const MAPSHAPER = "mapshaper@0.8.41";

/** Steps of a degree in the shapes: about 200 m. */
const GRID = 500;
/** Steps of a degree for a city: about 100 m. */
const CITY_GRID = 1000;

/** From this size a city is also found by its names in other languages. */
const KNOWN_ABROAD = 100_000;
const OTHER_NAMES = [
  "NAMEALT",
  "NAME_EN",
  "NAME_DE",
  "NAME_ES",
  "NAME_FR",
  "NAME_IT",
  "NAME_NL",
  "NAME_PL",
  "NAME_PT",
  "NAME_SV",
  "NAME_TR",
  "NAME_RU",
  "NAME_UK",
  "NAME_AR",
  "NAME_JA",
  "NAME_KO",
  "NAME_ZH",
];

/** Places that are part of a city, left, or wiped out. */
const NO_CITY = new Set(["PPLX", "PPLQ", "PPLH", "PPLW", "PPLCH"]);

async function download(work) {
  await mkdir(work, { recursive: true });
  await Promise.all(
    Object.entries(SOURCES).map(async ([name, url]) => {
      const file = path.join(work, name);
      if (existsSync(file)) return;
      const response = await fetch(url);
      if (!response.ok) throw new Error(`${url}: ${response.status}`);
      await writeFile(file, Buffer.from(await response.arrayBuffer()));
    }),
  );
}

function simplify(work, source, target, ...steps) {
  const file = path.join(work, target);
  execFileSync(
    "npx",
    [
      "--yes",
      MAPSHAPER,
      path.join(work, source),
      ...steps,
      "-o",
      file,
      "format=geojson",
      "precision=0.0001",
    ],
    { stdio: ["ignore", "ignore", "inherit"], cwd: work },
  );
  return file;
}

/** Numbers as bytes: small ones take one, and the sign is the lowest bit. */
class Bytes {
  #bytes = [];

  natural(value) {
    let rest = value;
    while (rest >= 128) {
      this.#bytes.push((rest % 128) | 128);
      rest = Math.floor(rest / 128);
    }
    this.#bytes.push(rest);
  }

  integer(value) {
    this.natural(value < 0 ? -value * 2 - 1 : value * 2);
  }

  toString() {
    return Buffer.from(this.#bytes).toString("base64");
  }
}

const polygons = (geometry) =>
  geometry === null
    ? []
    : geometry.type === "Polygon"
      ? [geometry.coordinates]
      : geometry.type === "MultiPolygon"
        ? geometry.coordinates
        : [];

/** For each shape: its code, its rings, and the steps from point to point. */
function pack(features, codeOf) {
  const bytes = new Bytes();
  let points = 0;
  bytes.natural(features.length);
  for (const feature of features) {
    const code = codeOf(feature);
    bytes.natural(code ? code.charCodeAt(0) : 0);
    bytes.natural(code ? code.charCodeAt(1) : 0);
    const rings = polygons(feature.geometry).flat();
    bytes.natural(rings.length);
    for (const ring of rings) {
      // The last point is the first one again.
      const open = ring.slice(0, -1);
      bytes.natural(open.length);
      let [x, y] = [0, 0];
      for (const [longitude, latitude] of open) {
        const next = [
          Math.round(longitude * GRID),
          Math.round(latitude * GRID),
        ];
        bytes.integer(next[0] - x);
        bytes.integer(next[1] - y);
        [x, y] = next;
      }
      points += open.length;
    }
  }
  return { data: bytes.toString(), points };
}

const readJson = async (file) => JSON.parse(await readFile(file, "utf8"));

/** The countries of GeoNames: their code by number. */
async function countryCodes(work) {
  const text = await readFile(path.join(work, "countryInfo.txt"), "utf8");
  return new Map(
    text
      .split("\n")
      .filter((line) => line && !line.startsWith("#"))
      .map((line) => line.split("\t"))
      .map(([code, , number]) => [number.padStart(3, "0"), code]),
  );
}

/** World Atlas has no number for these. */
const BY_NAME = { Kosovo: "XK" };

async function world(work) {
  const codes = await countryCodes(work);
  const [countries, lakes, urban] = [
    simplify(
      work,
      "countries.topo.json",
      "countries.json",
      "-drop",
      "target=land",
      "-simplify",
      "weighted",
      "9%",
      "keep-shapes",
      "-clean",
    ),
    simplify(
      work,
      "lakes.geojson",
      "lakes.json",
      "-filter",
      "scalerank <= 6",
      "-simplify",
      "weighted",
      "12%",
    ),
    simplify(
      work,
      "urban.geojson",
      "urban.json",
      "-filter",
      "area_sqkm > 40",
      "-simplify",
      "weighted",
      "7%",
    ),
  ];
  const layers = {
    countries: pack((await readJson(countries)).features, (feature) =>
      feature.id
        ? codes.get(String(feature.id).padStart(3, "0"))
        : BY_NAME[feature.properties?.name],
    ),
    lakes: pack((await readJson(lakes)).features, () => null),
    urban: pack((await readJson(urban)).features, () => null),
  };
  for (const [name, { points, data }] of Object.entries(layers))
    console.log(`${name}: ${points} points, ${data.length} bytes`);
  return {
    grid: GRID,
    ...Object.fromEntries(
      Object.entries(layers).map(([name, { data }]) => [name, data]),
    ),
  };
}

/** Kilometers, good enough to match two entries of one city. */
function distance(a, b) {
  const x =
    (a.longitude - b.longitude) *
    Math.cos(((a.latitude + b.latitude) * Math.PI) / 360);
  return Math.hypot(x, a.latitude - b.latitude) * 111.2;
}

const fold = (name) =>
  name
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .toLowerCase();

async function cities(work) {
  const text = execFileSync(
    "unzip",
    ["-p", path.join(work, "cities15000.zip"), "cities15000.txt"],
    { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 },
  );
  const regions = new Map(
    (await readFile(path.join(work, "admin1.txt"), "utf8"))
      .split("\n")
      .filter(Boolean)
      .map((line) => line.split("\t"))
      .map(([code, name]) => [code, name]),
  );
  const list = text
    .split("\n")
    .filter(Boolean)
    .map((line) => line.split("\t"))
    .filter((row) => !NO_CITY.has(row[7]))
    .map((row) => ({
      name: row[1],
      latitude: Number(row[4]),
      longitude: Number(row[5]),
      country: row[8],
      region: regions.get(`${row[8]}.${row[10]}`) ?? "",
      population: Number(row[14]),
      zone: row[17],
      others: new Set(),
    }))
    .sort((a, b) => b.population - a.population);

  const known = list.filter((city) => city.population >= KNOWN_ABROAD);
  for (const { properties } of (await readJson(path.join(work, "places.geojson")))
    .features) {
    const at = {
      latitude: properties.LATITUDE,
      longitude: properties.LONGITUDE,
    };
    const names = OTHER_NAMES.map((key) => properties[key]).filter(Boolean);
    const city = known.find(
      (entry) =>
        distance(entry, at) < 40 &&
        (names.some((name) => fold(name) === fold(entry.name)) ||
          fold(properties.NAME) === fold(entry.name)),
    );
    if (!city) continue;
    const seen = new Set([fold(city.name)]);
    for (const name of names) {
      const key = fold(name);
      if (seen.has(key) || name.includes("|") || name.includes(",")) continue;
      seen.add(key);
      city.others.add(name);
    }
  }

  const index = (values) => {
    const unique = [...new Set(values)];
    return { unique, at: new Map(unique.map((value, i) => [value, i])) };
  };
  const countries = index(list.map((city) => city.country));
  const zones = index(list.map((city) => city.zone));
  const areas = index(list.map((city) => city.region));
  const rows = list.map((city) =>
    [
      city.name,
      countries.at.get(city.country),
      areas.at.get(city.region),
      zones.at.get(city.zone),
      Math.round(city.latitude * CITY_GRID),
      Math.round(city.longitude * CITY_GRID),
      Math.round(city.population / 1000),
      [...city.others].join(","),
    ].join("|"),
  );
  console.log(`cities: ${rows.length}`);
  return {
    grid: CITY_GRID,
    countries: countries.unique,
    regions: areas.unique,
    zones: zones.unique,
    rows: rows.join("\n"),
  };
}

const work = process.argv[2] ? path.resolve(process.argv[2]) : null;
if (!work) {
  console.error("usage: node scripts/build-map.mjs <work-dir>");
  process.exit(2);
}
await download(work);
await mkdir(out, { recursive: true });
for (const [name, value] of [
  ["world.json", await world(work)],
  ["cities.json", await cities(work)],
]) {
  const json = `${JSON.stringify(value, null, 2)}\n`;
  await writeFile(path.join(out, name), json);
  console.log(`${name}: ${json.length} bytes`);
}
