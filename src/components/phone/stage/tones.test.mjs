import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

import { stageTones } from "./tones.ts";

// The named ramp tokens, as globals.css defines them.
const css = readFileSync(
  new URL("../../../styles/globals.css", import.meta.url),
  "utf8",
);
const ramp = new Map(
  [
    ...css.matchAll(
      /(--(?:paper-[a-z]+|night-[a-z]+|white|black)):\s*([^;]+);/g,
    ),
  ].map(([, name, value]) => [name, value.trim()]),
);
const read = (name) => {
  const value = ramp.get(name);
  if (value === undefined) throw new Error(`${name} is not a ramp token`);
  return value;
};

const leaves = (value) =>
  typeof value === "string" ? [value] : Object.values(value).flatMap(leaves);

test("every stage tone is a named ramp token with an opaque hex value", () => {
  for (const dark of [false, true]) {
    for (const tone of leaves(stageTones(dark, read))) {
      assert.match(tone, /^#[0-9a-f]{6}$/i);
    }
  }
});

test("the theme changes the slab and the floor, not the glass or its art", () => {
  const light = stageTones(false, read);
  const dark = stageTones(true, read);
  assert.equal(light.body, read("--paper-raised"));
  assert.equal(dark.body, read("--night-raised"));
  assert.equal(light.fog, read("--paper-ground"));
  assert.equal(dark.fog, read("--night-ground"));
  assert.equal(light.glass, dark.glass);
  assert.deepEqual(light.art, dark.art);
});
