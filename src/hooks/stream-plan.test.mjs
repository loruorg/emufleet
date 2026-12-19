import assert from "node:assert/strict";
import test from "node:test";

import {
  FOCUS_DISPLAY,
  FOCUS_FPS,
  focusStreams,
  MAX_WALL_STREAMS,
  plannedStreams,
  TILE_DISPLAY,
  wallStreams,
} from "./stream-plan.ts";

const devices = [
  { id: "a", status: "running" },
  { id: "b", status: "running" },
  { id: "c", status: "stopped" },
  { id: "d", status: "running" },
];

const scene = (change = {}) => ({
  windowVisible: true,
  tab: "fleet",
  fleetStack: [],
  devices,
  selectedId: "b",
  tileFps: 2,
  ...change,
});

test("the fleet stage captures the front slab and its neighbours only", () => {
  const wants = plannedStreams(scene());
  assert.deepEqual(
    wants.map((want) => want.deviceId),
    ["a", "b"],
    "c is stopped and d is two slabs away",
  );
  assert.ok(wants.every((want) => want.fps === 2));
  assert.ok(wants.every((want) => want.display === TILE_DISPLAY));
});

test("the open device is captured alone, at the focus size and rate", () => {
  const wants = plannedStreams(
    scene({ fleetStack: [{ screen: "device", params: { id: "d" } }] }),
  );
  assert.deepEqual(wants, [
    { deviceId: "d", fps: FOCUS_FPS, display: FOCUS_DISPLAY },
  ]);
});

test("a screen over the device, another tab or a hidden window captures nothing", () => {
  assert.deepEqual(
    plannedStreams(
      scene({
        fleetStack: [
          { screen: "device", params: { id: "d" } },
          { screen: "section", params: { device: "d", section: "x" } },
        ],
      }),
    ),
    [],
  );
  assert.deepEqual(plannedStreams(scene({ tab: "settings" })), []);
  assert.deepEqual(plannedStreams(scene({ windowVisible: false })), []);
});

test("a stopped open device is not captured", () => {
  assert.deepEqual(
    plannedStreams(
      scene({ fleetStack: [{ screen: "device", params: { id: "c" } }] }),
    ),
    [],
  );
});

test("the open device keeps the focus rate whatever the tile rate", () => {
  const [want] = plannedStreams(
    scene({
      tileFps: 15,
      fleetStack: [{ screen: "device", params: { id: "a" } }],
    }),
  );
  assert.equal(want.fps, FOCUS_FPS);
});

test("the wall captures every running device at the tile rate", () => {
  const wants = plannedStreams(
    scene({ fleetStack: [{ screen: "wall", params: {} }] }),
  );
  assert.deepEqual(
    wants.map((want) => want.deviceId),
    ["a", "b", "d"],
  );
  for (const want of wants) {
    assert.equal(want.fps, 2);
    assert.deepEqual(want.display, TILE_DISPLAY);
  }
});

test("the wall captures at most its limit", () => {
  const many = Array.from({ length: MAX_WALL_STREAMS + 5 }, (_, index) => ({
    id: `d${index}`,
    status: "running",
  }));
  const wants = plannedStreams(
    scene({ devices: many, fleetStack: [{ screen: "wall", params: {} }] }),
  );
  assert.equal(wants.length, MAX_WALL_STREAMS);
});

test("a device window streams its device only while it can be captured", () => {
  assert.deepEqual(focusStreams({ id: "a", status: "running" }), [
    { deviceId: "a", fps: FOCUS_FPS, display: FOCUS_DISPLAY },
  ]);
  assert.deepEqual(focusStreams({ id: "c", status: "stopped" }), []);
  assert.deepEqual(focusStreams(null), []);
});

test("the fleet window streams the same tiles as the wall screen", () => {
  assert.deepEqual(
    wallStreams(devices, 4),
    plannedStreams(
      scene({ fleetStack: [{ screen: "wall", params: {} }], tileFps: 4 }),
    ),
  );
  assert.deepEqual(
    wallStreams(devices, 4).map((want) => want.deviceId),
    ["a", "b", "d"],
  );
});
