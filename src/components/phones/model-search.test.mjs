import assert from "node:assert/strict";
import test from "node:test";

import { findModels, makersOf } from "./model-search.ts";

const model = (maker, name, year = 2024) => ({
  id: `${maker}-${name}`.toLowerCase().replaceAll(" ", "-"),
  maker,
  name,
  year,
  processor: "Snapdragon 8 Gen 3",
});
const models = [
  model("Google", "Pixel 8", 2023),
  model("Google", "Pixel 8 Pro", 2023),
  model("Samsung", "Galaxy S24 Ultra"),
  model("Xiaomi", "14"),
];
const names = (text, maker = null) =>
  findModels(models, text, maker).flatMap((group) =>
    group.models.map((entry) => entry.name),
  );

test("the makers keep the order of the catalog", () => {
  assert.deepEqual(makersOf(models), ["Google", "Samsung", "Xiaomi"]);
});

test("every word counts, in any order", () => {
  assert.deepEqual(names("ultra s24"), ["Galaxy S24 Ultra"]);
  assert.deepEqual(names("xiaomi 14"), ["14"]);
  assert.deepEqual(names("google 2023"), ["Pixel 8", "Pixel 8 Pro"]);
  assert.deepEqual(names("nokia"), []);
});

test("without words there is everything, by maker", () => {
  assert.equal(names("").length, 4);
  assert.deepEqual(names("", "Google"), ["Pixel 8", "Pixel 8 Pro"]);
});
