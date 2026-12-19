import assert from "node:assert/strict";
import test from "node:test";

import {
  applyProgress,
  batchOf,
  maySweep,
  settle,
  totalsOf,
  transitions,
  unpackFraction,
} from "./download-model.ts";

const event = (phase, bytes = null, total = null, pkg = "emulator") => ({
  package: pkg,
  phase,
  bytes,
  total,
  message: "",
});

test("a retry after a failure starts a new job with its own bytes", () => {
  let job = applyProgress(undefined, event("download", 10, 100), 0);
  job = applyProgress(job, event("failed"), 10);
  assert.equal(job.outcome, "failed");
  const retry = applyProgress(job, event("download", 20, 100), 20);
  assert.equal(retry.outcome, "running");
  assert.equal(retry.bytes, 20);
  assert.notEqual(retry.attempt, job.attempt);
});

test("a late terminal event cannot reopen a finished job", () => {
  const done = applyProgress(undefined, event("done"), 0);
  assert.equal(applyProgress(done, event("cancelled"), 1), done);
});

test("unpack bytes are kept apart from archive bytes", () => {
  let job = applyProgress(undefined, event("download", 100, 100), 0);
  job = applyProgress(job, event("extract", 50, 400), 1000);
  assert.equal(job.bytes, 100);
  assert.equal(job.total, 100);
  assert.equal(job.unpacked, 50);
  assert.equal(unpackFraction(job), 0.125);
});

test("a pause keeps the bytes and ends the run", () => {
  let job = applyProgress(undefined, event("download", 30, 100), 0);
  job = applyProgress(job, event("paused", 40, 100), 10);
  assert.equal(job.outcome, "paused");
  assert.equal(job.terminal, true);
  assert.equal(job.bytes, 40);
  assert.equal(job.phase, "download");
});

test("a finished job stays in the sum until the queue is empty", () => {
  const tools = settle(
    applyProgress(undefined, event("download", 50, 50, "platform-tools"), 0),
    "platform-tools",
    "done",
  );
  const image = applyProgress(
    undefined,
    event("download", 100, 1000, "image"),
    0,
  );
  const totals = totalsOf([tools, image]);
  assert.equal(totals.bytes, 150);
  assert.equal(totals.total, 1050);
  assert.equal(totals.active.length, 1);
  assert.equal(maySweep([tools, image]), false);
  assert.deepEqual(batchOf([tools]), []);
  assert.equal(maySweep([tools]), true);
});

test("every start and end is reported once, whoever started it", () => {
  const running = applyProgress(undefined, event("download", 1, 2), 0);
  assert.deepEqual(
    transitions({}, { emulator: running }).map((t) => t.kind),
    ["started"],
  );
  const done = applyProgress(running, event("done"), 1);
  assert.deepEqual(
    transitions({ emulator: running }, { emulator: done }).map((t) => t.kind),
    ["finished"],
  );
  assert.deepEqual(transitions({ emulator: done }, { emulator: done }), []);
  // An agent install seen only by its last event still reloads the lists.
  const agent = applyProgress(undefined, event("done"), 0);
  assert.deepEqual(
    transitions({}, { emulator: agent }).map((t) => t.kind),
    ["finished"],
  );
});
