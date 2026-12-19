import assert from "node:assert/strict";
import test from "node:test";

import {
  ADDABLE,
  applyDeviceEvent,
  blankStep,
  formatMs,
  freeName,
  loopMs,
  moveStep,
  playedShare,
  readFraction,
  readMs,
  shortcutOf,
  viewsOf,
} from "./model.ts";

const key = (change) => ({
  key: "1",
  code: "Digit1",
  ctrlKey: false,
  metaKey: false,
  altKey: false,
  shiftKey: false,
  ...change,
});

test("every addable kind has a blank step that plays", () => {
  for (const kind of ADDABLE) {
    const step = blankStep(kind);
    assert.equal(step.kind, kind);
    assert.ok(step.delayMs >= 0);
  }
});

test("a loop adds delays and action time, divided by speed", () => {
  const steps = [
    { kind: "tap", x: 0.5, y: 0.5, delayMs: 100 },
    { kind: "swipe", x: 0, y: 0, toX: 1, toY: 1, durationMs: 300, delayMs: 50 },
    { kind: "wait", ms: 550, delayMs: 0 },
  ];
  assert.equal(loopMs(steps), 1000);
  assert.equal(loopMs(steps, 2), 500);
  assert.equal(loopMs(steps, 0.25), 4000);
});

test("times read short", () => {
  assert.equal(formatMs(250), "250 ms");
  assert.equal(formatMs(1200), "1.2 s");
  assert.equal(formatMs(2000), "2 s");
  assert.equal(formatMs(42_000), "42 s");
  assert.equal(formatMs(185_000), "3:05");
});

test("fields read fractions and milliseconds, or nothing", () => {
  assert.equal(readFraction("0.25"), 0.25);
  assert.equal(readFraction("1.7"), 1);
  assert.equal(readFraction("-2"), 0);
  assert.equal(readFraction(""), null);
  assert.equal(readFraction("x"), null);
  assert.equal(readMs("120"), 120);
  assert.equal(readMs("-1"), null);
  assert.equal(readMs("9999999"), 3_600_000);
});

test("a step moves to its new place", () => {
  assert.deepEqual(moveStep(["a", "b", "c"], 0, 2), ["b", "c", "a"]);
  assert.deepEqual(moveStep(["a", "b", "c"], 2, 0), ["c", "a", "b"]);
  assert.deepEqual(moveStep(["a", "b", "c"], 1, 1), ["a", "b", "c"]);
});

test("a shortcut needs a modifier, except a function key", () => {
  assert.equal(
    shortcutOf(key({ ctrlKey: true, shiftKey: true })),
    "Ctrl+Shift+1",
  );
  assert.equal(shortcutOf(key({ altKey: true, key: "¡" })), "Alt+1");
  assert.equal(shortcutOf(key({})), null);
  assert.equal(
    shortcutOf(key({ key: "Control", code: "ControlLeft", ctrlKey: true })),
    null,
  );
  assert.equal(shortcutOf(key({ key: "F5", code: "F5" })), "F5");
  assert.equal(
    shortcutOf(key({ key: "m", code: "KeyM", metaKey: true })),
    "Cmd+M",
  );
});

test("device events replace the view of that device only", () => {
  const event = (deviceId, stepIndex) => ({
    runId: "r",
    macroId: "m",
    macroName: "Farm",
    device: {
      deviceId,
      state: "playing",
      loopIndex: 0,
      stepIndex,
      stepCount: 4,
      loops: 2,
      error: null,
    },
  });
  let views = applyDeviceEvent({}, event("a", 0));
  views = applyDeviceEvent(views, event("b", 1));
  views = applyDeviceEvent(views, event("a", 3));
  assert.equal(views.a.stepIndex, 3);
  assert.equal(views.b.stepIndex, 1);
  assert.equal(playedShare(views.a), 0.5);
});

test("the newest run of a device wins", () => {
  const run = (id, stepIndex) => ({
    id,
    macroId: "m",
    macroName: id,
    options: { speed: 1, repeat: { mode: "forever" }, gapMs: 0 },
    startedAt: "t",
    devices: [
      {
        deviceId: "a",
        state: "done",
        loopIndex: 0,
        stepIndex,
        stepCount: 1,
        loops: null,
        error: null,
      },
    ],
  });
  const views = viewsOf([run("new", 1), run("old", 0)]);
  assert.equal(views.a.macroName, "new");
  assert.equal(playedShare(views.a), null);
});

test("a free name skips the names in use", () => {
  assert.equal(freeName("Recording", []), "Recording 1");
  assert.equal(
    freeName("Recording", ["Recording 1", "Recording 2"]),
    "Recording 3",
  );
});
