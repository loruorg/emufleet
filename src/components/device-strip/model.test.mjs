import assert from "node:assert/strict";
import test from "node:test";

import { foldKeys, KEY_GROUPS, stripLength } from "./model.ts";

const ALL = KEY_GROUPS.flat();

test("a strip with room shows every key", () => {
  const full = stripLength(KEY_GROUPS);
  assert.deepEqual(foldKeys(full), {
    shown: KEY_GROUPS.map((group) => [...group]),
    folded: [],
  });
});

test("no key is lost or cut off at any length", () => {
  for (let length = 160; length < 700; length += 1) {
    const { shown, folded } = foldKeys(length);
    assert.ok(stripLength(shown) <= length, `${length}`);
    assert.deepEqual([...shown.flat(), ...folded].sort(), [...ALL].sort());
  }
});

test("the screenshot goes first, and Rotate and Back stay", () => {
  assert.deepEqual(foldKeys(stripLength(KEY_GROUPS) - 1).folded, [
    "screenshot",
  ]);
  const small = foldKeys(210).shown.flat();
  assert.deepEqual(small, ["rotate", "back"]);
});
