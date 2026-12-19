import assert from "node:assert/strict";
import test from "node:test";

import { applyProgress } from "../../hooks/download-model.ts";
import { packageDone, plannedBytes, runProgress } from "./setup-model.ts";

const PACKAGES = [
  { path: "platform-tools", role: "platform_tools", size: 10 },
  { path: "emulator", role: "emulator", size: 300 },
  { path: "image", role: "system_image", size: 1000 },
];

const view = (patch = {}) => ({
  stage: "downloading",
  end: null,
  packages: PACKAGES,
  latched: [],
  ...patch,
});

const progress = (pkg, phase, bytes = null, total = null) => ({
  package: pkg,
  phase,
  bytes,
  total,
  message: "",
});

function jobsOf(...events) {
  const jobs = {};
  for (const event of events)
    jobs[event.package] = applyProgress(jobs[event.package], event, 0);
  return jobs;
}

test("a finished package stays done after its row leaves the store", () => {
  const latched = view({ latched: ["platform-tools", "emulator"] });
  assert.equal(packageDone(latched, {}, "platform-tools"), true);
  assert.equal(packageDone(latched, {}, "image"), false);
  const jobs = jobsOf(progress("image", "done", 1000, 1000));
  assert.equal(packageDone(view(), jobs, "image"), true);
});

test("the real size comes from the plan", () => {
  assert.equal(plannedBytes(PACKAGES), 1310);
  assert.equal(plannedBytes([]), null);
});

test("run progress counts finished and unpacking packages in full", () => {
  assert.equal(runProgress(view({ packages: [] }), {}), null);
  const jobs = jobsOf(
    progress("platform-tools", "done", 10, 10),
    progress("emulator", "extract", 300, 300),
    progress("image", "download", 250, 1000),
  );
  const result = runProgress(view(), jobs);
  assert.equal(result.total, 1310);
  assert.equal(result.bytes, 560);
  assert.ok(Math.abs(result.fraction - 560 / 1310) < 1e-9);
  assert.equal(result.finishing, false);
});

test("a latched run with nothing left is finishing", () => {
  const all = view({ latched: ["platform-tools", "emulator", "image"] });
  const result = runProgress(all, {});
  assert.equal(result.fraction, 1);
  assert.equal(result.finishing, true);
});
