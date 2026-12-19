import assert from "node:assert/strict";
import test from "node:test";

import {
  BARRIERS,
  barrierMask,
  barrierScore,
  firstPending,
} from "./barriers.ts";

const event = (transport, system, animation, packages) => ({
  id: "a",
  status: "booting",
  port: 5554,
  error_message: null,
  boot: {
    serial: "emulator-5554",
    transport_online: transport,
    system_boot_completed: system,
    boot_animation_stopped: animation,
    package_manager_ready: packages,
  },
  stalled_at: null,
});

// The audit's U10: on Android 15 the boot animation property stays empty, so
// three of four barriers pass and the count named the fourth ("pm ready").
// The barrier the boot waits on is the boot animation.
test("the ladder names the first barrier not passed, not the count", () => {
  const report = event(true, true, false, true);
  assert.equal(barrierScore(report, "booting"), 3);
  const mask = barrierMask(report, "booting");
  assert.equal(BARRIERS[firstPending(mask)], "boot_animation");
});

test("a mask holds each barrier in its own bit", () => {
  assert.equal(
    barrierMask(event(true, false, false, false), "booting"),
    0b0001,
  );
  assert.equal(barrierMask(event(true, true, false, true), "booting"), 0b1011);
  assert.equal(barrierMask(null, "running"), 0b1111);
  assert.equal(barrierMask(null, "booting"), 0);
});

test("a ladder with every barrier passed has none pending", () => {
  assert.equal(firstPending(0b1111), BARRIERS.length);
  assert.equal(firstPending(0), 0);
});
