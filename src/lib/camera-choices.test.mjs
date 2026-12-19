import assert from "node:assert/strict";
import test from "node:test";

import { cameraChoices, sourceKey } from "./camera-choices.ts";

const webcams = [{ id: "webcam0", name: "MacBook Pro Camera" }];

test("the back camera offers the virtual scene and the front does not", () => {
  const back = cameraChoices("back", webcams, { kind: "emulated" });
  assert.deepEqual(
    back.map((choice) => choice.key),
    ["emulated", "virtualScene", "webcam:webcam0", "none"],
  );
  const front = cameraChoices("front", webcams, { kind: "none" });
  assert.deepEqual(
    front.map((choice) => choice.key),
    ["emulated", "webcam:webcam0", "none"],
  );
  assert.equal(back[2].name, "MacBook Pro Camera");
});

test("a saved webcam the host lost stays in the list", () => {
  const current = { kind: "webcam", id: "webcam3" };
  const choices = cameraChoices("front", [], current);
  assert.ok(choices.some((choice) => choice.key === sourceKey(current)));
});

test("each source has one key", () => {
  assert.equal(sourceKey({ kind: "webcam", id: "webcam1" }), "webcam:webcam1");
  assert.equal(sourceKey({ kind: "none" }), "none");
});
