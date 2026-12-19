import assert from "node:assert/strict";
import test from "node:test";

import { drivenGroup, specFromSelection } from "./sync-model.ts";

const group = (change = {}) => ({
  id: "g",
  name: "Group",
  leaderId: "a",
  followerIds: ["b", "c"],
  enabled: true,
  pausedIds: [],
  policy: "scaleToEachDevice",
  createdAt: "2026-11-15T00:00:00Z",
  ...change,
});

test("a leader of an enabled group drives it", () => {
  assert.equal(drivenGroup([group()], "a")?.id, "g");
});

test("a follower does not drive the group", () => {
  assert.equal(drivenGroup([group()], "b"), null);
});

test("a paused group, a paused leader or all followers paused drive nothing", () => {
  assert.equal(drivenGroup([group({ enabled: false })], "a"), null);
  assert.equal(drivenGroup([group({ pausedIds: ["a"] })], "a"), null);
  assert.equal(drivenGroup([group({ pausedIds: ["b", "c"] })], "a"), null);
  assert.equal(drivenGroup([group({ pausedIds: ["b"] })], "a")?.id, "g");
});

test("the focused device leads a group made from a selection", () => {
  assert.deepEqual(specFromSelection(["a", "b", "c"], "c", "Mine"), {
    name: "Mine",
    leaderId: "c",
    followerIds: ["a", "b"],
    policy: "scaleToEachDevice",
  });
});

test("one device, or one device twice, is not a group", () => {
  assert.equal(specFromSelection(["a"], "a", "x"), null);
  assert.equal(specFromSelection(["a", "a"], "a", "x"), null);
});

test("without a focused device in the selection, the first one leads", () => {
  assert.equal(specFromSelection(["a", "b"], "z", "x")?.leaderId, "a");
});
