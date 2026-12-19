import assert from "node:assert/strict";
import test from "node:test";

import { shownStatus } from "./paused.ts";

test("a paused running device shows as paused", () => {
  assert.equal(shownStatus("running", true), "paused");
  assert.equal(shownStatus("running", false), "running");
});

test("a pause never hides another status", () => {
  for (const status of ["stopped", "booting", "stopping", "error"]) {
    assert.equal(shownStatus(status, true), status);
  }
});
