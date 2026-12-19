import assert from "node:assert/strict";
import test from "node:test";

import { applyStatus, idsKey, mergeDevices, sameEvent } from "./fleet-model.ts";

const device = (id, change = {}) => ({
  id,
  display_name: id.toUpperCase(),
  status: "stopped",
  port: 5554,
  error_message: null,
  ...change,
});

const event = (id, change = {}) => ({
  id,
  status: "booting",
  port: 5554,
  error_message: null,
  boot: null,
  stalled_at: null,
  ...change,
});

test("a repeated status event is the same event", () => {
  assert.equal(sameEvent(event("a"), event("a")), true);
  assert.equal(sameEvent(undefined, event("a")), false);
  assert.equal(
    sameEvent(event("a"), event("a", { stalled_at: "transport" })),
    false,
  );
});

test("an unchanged list read keeps the old array and objects", () => {
  const before = [device("a"), device("b")];
  const after = mergeDevices(before, [device("a"), device("b")]);
  assert.equal(after, before);
});

test("a changed device is new; the others keep their objects", () => {
  const before = [device("a"), device("b")];
  const after = mergeDevices(before, [
    device("a", { status: "running" }),
    device("b"),
  ]);
  assert.notEqual(after, before);
  assert.notEqual(after[0], before[0]);
  assert.equal(after[1], before[1]);
});

test("a new order is a new list with the same objects", () => {
  const before = [device("a"), device("b")];
  const after = mergeDevices(before, [device("b"), device("a")]);
  assert.notEqual(after, before);
  assert.equal(after[0], before[1]);
});

test("a status event that says nothing new keeps the list", () => {
  const before = [device("a", { status: "booting" })];
  assert.equal(applyStatus(before, event("a")), before);
  const after = applyStatus(before, event("a", { status: "running" }));
  assert.equal(after[0].status, "running");
});

test("the id key changes only with membership", () => {
  assert.equal(
    idsKey([device("a"), device("b", { status: "running" })]),
    idsKey([device("a"), device("b")]),
  );
  assert.notEqual(idsKey([device("a")]), idsKey([device("a"), device("b")]));
});
