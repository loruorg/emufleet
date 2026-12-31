import assert from "node:assert/strict";
import { test } from "node:test";

import { setupFraction, setupTimeLeft } from "./apps-progress.ts";

const running = (stage, done, total, rate = null) => ({
  state: "running",
  stage,
  done,
  total,
  rate,
  offline: false,
});

test("the bar never goes back from one part to the next", () => {
  const steps = [
    running("program", 0, 0),
    running("program", 10, 10),
    running("download", 0, 700),
    running("download", 350, 700),
    running("download", 700, 700),
    running("verify", 0, 700),
    running("verify", 700, 700),
    running("unpack", 0, 40),
    running("unpack", 40, 40),
    running("prepare", 0, 0),
  ].map(setupFraction);
  for (let i = 1; i < steps.length; i += 1)
    assert.ok(steps[i] >= steps[i - 1], `step ${i}`);
  assert.ok(steps.at(-1) < 1);
});

test("a wrong total never leaves the bar", () => {
  assert.equal(setupFraction(running("download", 900, 700)), 0.9);
  assert.equal(setupFraction(running("download", 5, 0)), 0.04);
});

test("time left needs a rate and a download", () => {
  assert.equal(setupTimeLeft(running("download", 100, 700, 200)), 3000);
  assert.equal(setupTimeLeft(running("download", 100, 700)), null);
  assert.equal(setupTimeLeft(running("unpack", 1, 40, 200)), null);
});
