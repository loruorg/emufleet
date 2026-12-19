import assert from "node:assert/strict";
import test from "node:test";

import { InputQueue, MAX_KEY_REPEAT, merge } from "./input-queue.ts";

const at = (x, y) => ({ tile: { width: 100, height: 200 }, x, y });

test("pointer moves keep only the latest point", () => {
  const merged = merge(
    { kind: "pointer", phase: "move", at: at(1, 1) },
    { kind: "pointer", phase: "move", at: at(5, 6) },
  );
  assert.deepEqual(merged, { kind: "pointer", phase: "move", at: at(5, 6) });
});

test("a pointer down or up is never folded away", () => {
  assert.equal(
    merge(
      { kind: "pointer", phase: "move", at: at(1, 1) },
      { kind: "pointer", phase: "up", at: at(1, 1) },
    ),
    null,
  );
  assert.equal(
    merge(
      { kind: "pointer", phase: "down", at: at(1, 1) },
      { kind: "pointer", phase: "move", at: at(2, 2) },
    ),
    null,
  );
});

test("wheel deltas add up from the first point", () => {
  const merged = merge(
    { kind: "scroll", at: at(10, 10), dx: 0, dy: 30 },
    { kind: "scroll", at: at(12, 12), dx: 4, dy: 20 },
  );
  assert.deepEqual(merged, { kind: "scroll", at: at(10, 10), dx: 4, dy: 50 });
});

test("a held key counts its repeats up to the limit", () => {
  const merged = merge(
    { kind: "key", key: "DEL", times: 2 },
    { kind: "key", key: "DEL", times: 1 },
  );
  assert.deepEqual(merged, { kind: "key", key: "DEL", times: 3 });
  assert.equal(
    merge(
      { kind: "key", key: "DEL", times: MAX_KEY_REPEAT },
      { kind: "key", key: "DEL", times: 1 },
    ),
    null,
  );
  assert.equal(
    merge(
      { kind: "key", key: "DEL", times: 1 },
      { kind: "key", key: "ENTER", times: 1 },
    ),
    null,
  );
});

test("text and the Enter after it keep their order", async () => {
  const sent = [];
  let release;
  const gate = new Promise((resolve) => {
    release = resolve;
  });
  const queue = new InputQueue(
    async (step) => {
      sent.push(step);
      if (sent.length === 1) await gate;
    },
    () => {},
  );
  queue.push({ kind: "text", text: "he" });
  queue.push({ kind: "text", text: "llo" });
  queue.push({ kind: "key", key: "ENTER", times: 1 });
  queue.push({ kind: "key", key: "ENTER", times: 1 });
  assert.equal(queue.backlog, 2, "the second text waits; the two keys join");
  release();
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(sent, [
    { kind: "text", text: "he" },
    { kind: "text", text: "llo" },
    { kind: "key", key: "ENTER", times: 2 },
  ]);
});

test("a failed step drops the steps waiting behind it, and reports once", async () => {
  const failures = [];
  const sent = [];
  let release;
  const gate = new Promise((resolve) => {
    release = resolve;
  });
  const queue = new InputQueue(
    async (step) => {
      sent.push(step.phase);
      await gate;
      throw new Error("device offline");
    },
    (error) => failures.push(error.message),
  );
  queue.push({ kind: "pointer", phase: "down", at: at(1, 1) });
  queue.push({ kind: "pointer", phase: "move", at: at(2, 2) });
  queue.push({ kind: "pointer", phase: "up", at: at(2, 2) });
  release();
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(sent, ["down"]);
  assert.deepEqual(failures, ["device offline"]);
  assert.equal(queue.backlog, 0);
});

test("a finger's move folds past other fingers' steps", async () => {
  const { fold } = await import("./input-queue.ts");
  const waiting = [
    { kind: "pointer", phase: "move", at: at(1, 1), finger: 2 },
    { kind: "pointer", phase: "move", at: at(9, 9), finger: 3 },
    { kind: "key", key: "BACK", times: 1 },
  ];
  assert.equal(
    fold(waiting, {
      kind: "pointer",
      phase: "move",
      at: at(4, 4),
      finger: 2,
    }),
    true,
  );
  assert.deepEqual(waiting[0].at, at(4, 4));
  assert.equal(waiting.length, 3);
});

test("a move never folds past a down or up of its own finger", async () => {
  const { fold } = await import("./input-queue.ts");
  const waiting = [
    { kind: "pointer", phase: "move", at: at(1, 1), finger: 2 },
    { kind: "pointer", phase: "up", at: at(1, 1), finger: 2 },
    { kind: "pointer", phase: "move", at: at(3, 3), finger: 4 },
  ];
  const step = { kind: "pointer", phase: "move", at: at(5, 5), finger: 2 };
  assert.equal(fold(waiting, step), false);
  assert.equal(
    merge(
      { kind: "pointer", phase: "move", at: at(1, 1), finger: 1 },
      { kind: "pointer", phase: "move", at: at(2, 2), finger: 2 },
    ),
    null,
  );
});
