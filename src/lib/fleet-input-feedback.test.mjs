import assert from "node:assert/strict";
import test from "node:test";

import { inputReachedDevice } from "./fleet-input-feedback.ts";

function outcome(delivered = []) {
  return {
    delivered: delivered.map((deviceId) => ({
      deviceId,
      path: "adb",
      fellBack: false,
      note: null,
    })),
    skipped: [],
    failures: [],
    points: [],
    geometry: null,
    outsidePicture: false,
  };
}

test("transport acknowledgement requires delivery to the driven device", () => {
  assert.equal(inputReachedDevice(outcome(["driven"]), "driven"), true);
  assert.equal(inputReachedDevice(outcome(["follower"]), "driven"), false);
  assert.equal(inputReachedDevice(outcome(), "driven"), false);
});

test("a follower failure does not erase confirmed delivery to the driven device", () => {
  const result = outcome(["driven"]);
  result.failures.push({ deviceId: "follower", message: "Unavailable" });
  assert.equal(inputReachedDevice(result, "driven"), true);
});

test("a skipped or failed driven device is never acknowledged as delivered", () => {
  const result = outcome(["follower"]);
  result.skipped.push({ deviceId: "driven", reason: "Paused" });
  result.failures.push({ deviceId: "driven", message: "Unavailable" });
  assert.equal(inputReachedDevice(result, "driven"), false);
});
