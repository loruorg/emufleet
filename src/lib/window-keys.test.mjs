import assert from "node:assert/strict";
import test from "node:test";

import { windowKeyAction } from "./window-keys.ts";

const press = (
  key,
  fullScreen = false,
  { mac = false, metaKey = false } = {},
) => windowKeyAction({ key, metaKey }, fullScreen, mac);

test("F11 turns full screen on and off", () => {
  assert.equal(press("F11"), "toggleFullScreen");
  assert.equal(press("F11", true), "toggleFullScreen");
});

test("Esc leaves full screen, and goes to the device otherwise", () => {
  assert.equal(press("Escape", true), "leaveFullScreen");
  assert.equal(press("Escape"), null);
  assert.equal(press("a", true), null);
});

test("Command W and M are for the window on macOS only", () => {
  assert.equal(press("w", false, { mac: true, metaKey: true }), "close");
  assert.equal(press("M", false, { mac: true, metaKey: true }), "minimize");
  assert.equal(press("w", false, { mac: true }), null);
  assert.equal(press("w", false, { metaKey: true }), null);
});
