import assert from "node:assert/strict";
import test from "node:test";

import { windowKeyAction } from "./window-keys.ts";

test("F11 turns full screen on and off", () => {
  assert.equal(windowKeyAction("F11", false), "toggleFullScreen");
  assert.equal(windowKeyAction("F11", true), "toggleFullScreen");
});

test("Esc leaves full screen, and goes to the device otherwise", () => {
  assert.equal(windowKeyAction("Escape", true), "leaveFullScreen");
  assert.equal(windowKeyAction("Escape", false), null);
  assert.equal(windowKeyAction("a", true), null);
});
