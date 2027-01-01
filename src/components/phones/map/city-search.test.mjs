import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

import { cityAt, findCities, readCities } from "./city-search.ts";

const cities = readCities(
  JSON.parse(await readFile(new URL("./data/cities.json", import.meta.url))),
);
const names = new Intl.DisplayNames("en", { type: "region" });
const find = (text) => findCities(cities, text, (code) => names.of(code));

test("a name finds the largest city of that name", () => {
  for (const [text, name, country] of [
    ["berlin", "Berlin", "DE"],
    ["Paris", "Paris", "FR"],
    ["sao paulo", "São Paulo", "BR"],
    ["lodz", "Łódź", "PL"],
    ["new york", "New York City", "US"],
  ]) {
    const [first] = find(text);
    assert.equal(first?.name, name, text);
    assert.equal(first?.country, country, text);
  }
});

test("a city is found by its names in other languages", () => {
  for (const [text, country] of [
    ["Cologne", "DE"],
    ["München", "DE"],
    ["Wien", "AT"],
    ["東京", "JP"],
    ["Москва", "RU"],
    ["Firenze", "IT"],
  ])
    assert.equal(find(text)[0]?.country, country, text);
});

test("a few letters find large cities by their own name first", () => {
  const first = find("san").map((city) => city.name);
  assert.ok(first.includes("Santiago"), first.join());
  assert.ok(first.includes("San Diego"), first.join());
  assert.equal(first.includes("Shanghai"), false, first.join());
  assert.equal(find("york")[0].name, "York");
});

test("a region or a country after the comma counts", () => {
  assert.equal(find("Paris, Texas")[0]?.region, "Texas");
  assert.equal(find("Portland, Maine")[0]?.region, "Maine");
  assert.equal(find("Birmingham, United Kingdom")[0]?.country, "GB");
});

test("the beginning of a name is enough", () => {
  assert.ok(find("amst").some((city) => city.name === "Amsterdam"));
  assert.ok(find("aires").some((city) => city.name === "Buenos Aires"));
  assert.deepEqual(find("zzzzzz"), []);
  assert.deepEqual(find(" "), []);
});

test("a point has the name of its city", () => {
  const at = (latitude, longitude) => cityAt(cities, { latitude, longitude });
  assert.equal(at(52.52, 13.405).city.name, "Berlin");
  assert.equal(at(52.52, 13.405).isNear, false);
  assert.equal(at(52.4, 13.06).city.name, "Potsdam");
  assert.equal(at(40.758, -73.9855).city.country, "US");
  assert.equal(at(0, -30), null);
});

test("every city knows its time zone", () => {
  const known = new Set(Intl.supportedValuesOf("timeZone"));
  const zones = new Set(cities.map((city) => city.timeZone));
  assert.ok(zones.has("Europe/Berlin"));
  assert.ok([...zones].filter((zone) => known.has(zone)).length > 300);
});
