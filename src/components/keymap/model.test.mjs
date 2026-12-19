import assert from "node:assert/strict";
import test from "node:test";

import { KeymapEngine } from "./engine.ts";
import {
  aimStep,
  controlForStick,
  controlsForButton,
  joystickPoint,
  keyLabel,
  keyVector,
  newlyPressed,
  pickProfile,
  pressedButtons,
  stickVector,
  tilePoint,
  twoFingers,
  wheelSpread,
} from "./model.ts";
import { TEMPLATE_IDS, templateControls } from "./templates.ts";

const WASD = { up: "KeyW", down: "KeyS", left: "KeyA", right: "KeyD" };
const near = (actual, expected, epsilon = 1e-9) =>
  assert.ok(
    Math.abs(actual - expected) < epsilon,
    `${actual} is not ${expected}`,
  );

test("keys give a direction of length 1, diagonals included", () => {
  assert.deepEqual(keyVector(new Set(), WASD), { x: 0, y: 0 });
  assert.deepEqual(keyVector(new Set(["KeyW"]), WASD), { x: 0, y: -1 });
  const diagonal = keyVector(new Set(["KeyW", "KeyD"]), WASD);
  near(diagonal.x, Math.SQRT1_2);
  near(diagonal.y, -Math.SQRT1_2);
  assert.deepEqual(keyVector(new Set(["KeyA", "KeyD"]), WASD), {
    x: 0,
    y: 0,
  });
});

test("a stick has a dead zone and a length of at most 1", () => {
  assert.deepEqual(stickVector(0.1, 0.05), { x: 0, y: 0 });
  const full = stickVector(1, 1);
  near(Math.hypot(full.x, full.y), 1);
  const half = stickVector(0.59, 0);
  near(half.x, 0.5, 1e-2);
});

test("the joystick finger moves the same pixels up as sideways", () => {
  const center = { x: 0.2, y: 0.7 };
  // A landscape screen twice as wide as it is high.
  const right = joystickPoint(center, 0.1, { x: 1, y: 0 }, 2);
  const up = joystickPoint(center, 0.1, { x: 0, y: -1 }, 2);
  near(right.x, 0.3);
  near(up.y, 0.5);
  const clamped = joystickPoint({ x: 0.02, y: 0.5 }, 0.1, { x: -1, y: 0 }, 1);
  assert.equal(clamped.x, 0);
});

test("aim moves the finger and goes back to the anchor past the radius", () => {
  const anchor = { x: 0.5, y: 0.5 };
  const small = aimStep(anchor, anchor, 10, 0, 0.1, 1, 1);
  assert.equal(small.recenter, false);
  assert.ok(small.at.x > 0.5);
  const far = aimStep(anchor, anchor, 1000, 0, 0.1, 1, 1);
  assert.equal(far.recenter, true);
  assert.deepEqual(far.at, anchor);
});

test("a fraction is sent as a 1 by 1 tile stretched to the screen", () => {
  assert.deepEqual(tilePoint({ x: 0.25, y: 1.4 }), {
    tile: { width: 1, height: 1 },
    x: 0.25,
    y: 1,
    fit: "fill",
  });
});

test("the profile for the app on this device wins, then any device, then the fallback", () => {
  const profile = (id, pkg, deviceId) => ({
    id,
    name: id,
    package: pkg,
    deviceId,
    controls: [],
    updatedAt: "",
  });
  const profiles = [
    profile("fallback", null, "dev"),
    profile("app", "com.game", null),
    profile("app-here", "com.game", "dev"),
    profile("app-there", "com.game", "other"),
  ];
  assert.equal(pickProfile(profiles, "dev", "com.game")?.id, "app-here");
  assert.equal(pickProfile(profiles, "x", "com.game")?.id, "app");
  assert.equal(pickProfile(profiles, "dev", "com.other")?.id, "fallback");
  assert.equal(pickProfile(profiles, "x", null), null);
});

test("gamepad buttons and sticks map to controls", () => {
  const controls = templateControls("shooter");
  assert.deepEqual(
    controlsForButton(controls, 0).map((c) => c.id),
    ["jump"],
  );
  assert.equal(controlForStick(controls, "left")?.id, "move");
  assert.equal(controlForStick(controls, "right")?.id, "aim");
  const pressed = pressedButtons([
    { pressed: false, value: 0 },
    { pressed: true, value: 1 },
    { pressed: false, value: 0.8 },
  ]);
  assert.deepEqual([...pressed], [1, 2]);
  assert.equal(newlyPressed(new Set([1]), pressed), 2);
  assert.equal(newlyPressed(pressed, pressed), null);
});

test("a pinch mirrors the pointer through the center and a turn keeps the spread", () => {
  const center = { x: 0.5, y: 0.5 };
  const [a, b] = twoFingers({ x: 0.7, y: 0.5 }, center, 1, null);
  near(a.x, 0.7);
  near(b.x, 0.3);
  const [c, d] = twoFingers({ x: 0.5, y: 0.9 }, center, 1, { spread: 0.2 });
  near(c.y, 0.7);
  near(d.y, 0.3);
  assert.ok(wheelSpread(0.14, -100) > 0.14);
  assert.ok(wheelSpread(0.14, 100) < 0.14);
  assert.equal(wheelSpread(0.44, -10_000), 0.45);
});

test("key labels are short", () => {
  assert.equal(keyLabel("KeyW"), "W");
  assert.equal(keyLabel("Digit4"), "4");
  assert.equal(keyLabel("ArrowUp"), "↑");
  assert.equal(keyLabel(null), "");
});

test("every template has unique ids and positions on the screen", () => {
  for (const id of TEMPLATE_IDS) {
    const controls = templateControls(id);
    assert.equal(new Set(controls.map((c) => c.id)).size, controls.length);
    for (const control of controls) {
      assert.ok(control.x >= 0 && control.x <= 1, `${id} ${control.id} x`);
      assert.ok(control.y >= 0 && control.y <= 1, `${id} ${control.id} y`);
    }
  }
});

function engineWith(controls) {
  const steps = [];
  const engine = new KeymapEngine({
    send: (step) => steps.push(step),
    aspect: () => 2,
    sync: () => false,
  });
  engine.setProfile({
    id: "p",
    name: "p",
    package: "com.game",
    deviceId: null,
    controls,
    updatedAt: "",
  });
  return { engine, steps };
}

test("the joystick, aim and a hold are down at the same time on their own fingers", () => {
  const { engine, steps } = engineWith(templateControls("shooter"));
  assert.equal(engine.keyDown("KeyW"), true);
  assert.equal(engine.keyDown("Backquote"), true);
  assert.equal(engine.aimOn, true);
  assert.equal(engine.keyDown("KeyC"), true);
  const fingers = engine.fingersDown();
  assert.equal(fingers.length, 3);
  assert.equal(new Set(fingers).size, 3);
  assert.ok(fingers.every((finger) => finger >= 2));

  // The joystick went down at its center, then moved up.
  const joystick = steps.filter((s) => s.finger === steps[0].finger);
  assert.deepEqual(
    joystick.map((s) => s.phase),
    ["down", "move"],
  );
  near(joystick[1].at.y, 0.72 - 0.08 * 2);

  engine.mouseMove(20, 0);
  assert.equal(engine.mouseButton(true), true);
  assert.equal(engine.fingersDown().length, 4);
  assert.equal(engine.keyDown("Escape"), true);
  assert.equal(engine.aimOn, false);
  engine.releaseAll();
  assert.deepEqual(engine.fingersDown(), []);
  const downs = steps.filter((s) => s.phase === "down").length;
  const ups = steps.filter((s) => s.phase === "up").length;
  assert.equal(downs, ups);
});

test("a key the profile does not use is left for the device", () => {
  const { engine, steps } = engineWith(templateControls("moba"));
  assert.equal(engine.keyDown("KeyZ"), false);
  assert.equal(engine.keyUp("KeyZ"), false);
  assert.equal(steps.length, 0);
});

test("a tap lifts its finger after a short hold", async () => {
  const { engine, steps } = engineWith(templateControls("moba"));
  engine.keyDown("KeyQ");
  engine.keyUp("KeyQ");
  assert.deepEqual(
    steps.map((s) => s.phase),
    ["down"],
  );
  await new Promise((resolve) => setTimeout(resolve, 120));
  assert.deepEqual(
    steps.map((s) => s.phase),
    ["down", "up"],
  );
});

test("the left stick drives the joystick and a pad button taps", () => {
  const { engine, steps } = engineWith(templateControls("moba"));
  engine.pad({ x: 1, y: 0 }, { x: 0, y: 0 }, new Set([0]));
  assert.equal(engine.fingersDown().length, 2);
  engine.pad({ x: 0, y: 0 }, { x: 0, y: 0 }, new Set());
  assert.ok(steps.some((s) => s.phase === "up"));
  engine.releaseAll();
});
