import assert from "node:assert/strict";
import test from "node:test";

import { firstLetter, gridColumns, moveInGrid } from "./grid-model.ts";

/** The width of the grid in a window: 16px of air on each side. */
const inside = (window) => window - 32;

test("four icons stand side by side in the default window", () => {
  assert.equal(gridColumns(inside(430), ["Notes"]), 4);
  assert.equal(gridColumns(inside(430), ["NextcloudPhotoWidget"]), 4);
});

test("the smallest window keeps four until a name needs the room", () => {
  assert.equal(gridColumns(inside(360), ["Notes", "Weather"]), 4);
  assert.equal(gridColumns(inside(360), ["Notes", "NextcloudPhotos"]), 3);
  assert.equal(
    gridColumns(inside(360), ["Privacy Friendly Circuit Training"]),
    3,
  );
});

test("a wide window has one more, and never more than five", () => {
  assert.equal(gridColumns(inside(544), []), 5);
  assert.equal(gridColumns(2000, []), 5);
  assert.equal(gridColumns(120, []), 3);
});

test("arrows move by one and by a row", () => {
  assert.equal(moveInGrid("ArrowRight", 0, 6, 4), 1);
  assert.equal(moveInGrid("ArrowRight", 5, 6, 4), 5);
  assert.equal(moveInGrid("ArrowLeft", 0, 6, 4), 0);
  assert.equal(moveInGrid("ArrowDown", 1, 6, 4), 5);
  assert.equal(moveInGrid("ArrowUp", 5, 6, 4), 1);
  assert.equal(moveInGrid("ArrowUp", 2, 6, 4), 2);
});

test("down from a full row over a short one goes to its end", () => {
  assert.equal(moveInGrid("ArrowDown", 3, 6, 4), 5);
  assert.equal(moveInGrid("ArrowDown", 5, 6, 4), 5);
});

test("other keys do not move", () => {
  assert.equal(moveInGrid("Enter", 2, 6, 4), null);
  assert.equal(moveInGrid("Home", 2, 6, 4), 0);
  assert.equal(moveInGrid("End", 2, 6, 4), 5);
});

test("the letter of a tile is the first letter of the name", () => {
  assert.equal(firstLetter(" notes"), "N");
  assert.equal(firstLetter("électricité"), "É");
  assert.equal(firstLetter("日本語"), "日");
  assert.equal(firstLetter("👩‍🍳 Cook"), "👩‍🍳");
  assert.equal(firstLetter(""), "?");
});
