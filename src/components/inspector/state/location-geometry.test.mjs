import assert from "node:assert/strict";
import test from "node:test";

import {
  BOTTOM,
  extentFor,
  LEFT,
  markerMotion,
  nudge,
  pathFor,
  project,
  RIGHT,
  readFix,
  readNumber,
  TOP,
  turnTo,
  unproject,
  WORLD,
} from "./location-geometry.ts";

const london = { north: 51.52, south: 51.5, east: -0.1, west: -0.14 };

const inside = (extent, point) =>
  point.longitude > extent.west &&
  point.longitude < extent.east &&
  point.latitude > extent.south &&
  point.latitude < extent.north;

test("with no route the frame is the whole world", () => {
  assert.deepEqual(extentFor(null, [{ latitude: 10, longitude: 10 }]), WORLD);
});

test("I22: a marker outside the route box is inside the frame", () => {
  const tokyo = { latitude: 35.68, longitude: 139.77 };
  const extent = extentFor(london, [tokyo, null]);
  assert.ok(inside(extent, tokyo), JSON.stringify(extent));
  assert.ok(inside(extent, { latitude: 51.51, longitude: -0.12 }));
  const [x, y] = project(tokyo, extent);
  assert.ok(x > LEFT && x < RIGHT && y > TOP && y < BOTTOM);
});

test("a tiny route still gets a frame of about 170 m", () => {
  const point = { north: 1, south: 1, east: 2, west: 2 };
  const extent = extentFor(point);
  assert.ok(extent.east - extent.west >= 0.0015);
  assert.ok(extent.north - extent.south >= 0.0015);
});

test("a click maps back to the position it shows", () => {
  const extent = extentFor(london);
  const point = { latitude: 51.507, longitude: -0.127 };
  const [x, y] = project(point, extent);
  const back = unproject(x, y, extent);
  assert.ok(Math.abs(back.latitude - point.latitude) < 1e-9);
  assert.ok(Math.abs(back.longitude - point.longitude) < 1e-9);
});

test("a click outside the drawing area is held to the frame and the globe", () => {
  const corner = unproject(-50, -50, WORLD);
  assert.deepEqual(corner, { latitude: 90, longitude: -180 });
});

test("a jump starts a new stroke and is never skipped", () => {
  const points = Array.from({ length: 1000 }, (_, n) => ({
    latitude: n / 1000,
    longitude: 0,
    jump: n === 501,
  }));
  const d = pathFor(points, extentFor(london), 100);
  const moves = d.split(" ").filter((part) => part === "M");
  assert.equal(moves.length, 2, "one stroke, then one after the jump");
  assert.ok(d.split(" ").filter((part) => part === "L").length <= 120);
});

test("the arrow keys move the target and hold it to the frame", () => {
  const extent = extentFor(london);
  const start = { latitude: 51.51, longitude: -0.12 };
  const right = nudge(start, "ArrowRight", extent, false);
  assert.ok(right.longitude > start.longitude);
  assert.equal(right.latitude, start.latitude);
  let far = start;
  for (let i = 0; i < 100; i += 1) far = nudge(far, "ArrowUp", extent, true);
  assert.equal(far.latitude, extent.north);
  assert.equal(nudge(start, "Enter", extent, false), null);
});

test("route ticks glide for one tick; jumps and pins do not", () => {
  assert.deepEqual(markerMotion({ jump: false }, 4), {
    "--geo-glide": "250ms",
    "--geo-ease": "linear",
  });
  assert.deepEqual(markerMotion({ jump: false }, 1)["--geo-glide"], "1000ms");
  assert.deepEqual(markerMotion({ jump: true }, 1), { "--geo-glide": "0ms" });
  assert.deepEqual(markerMotion(null, 1), {});
});

test("the marker turns the short way", () => {
  assert.equal(turnTo(350, 10), 370);
  assert.equal(turnTo(10, 350), -10);
  assert.equal(turnTo(720, 90), 810);
  assert.equal(turnTo(90, Number.NaN), 90);
});

test("I20: an empty field is empty, not zero", () => {
  assert.deepEqual(readNumber(""), { kind: "empty" });
  assert.deepEqual(readNumber("   "), { kind: "empty" });
  assert.deepEqual(readNumber("−0.1276"), { kind: "number", value: -0.1276 });
  assert.deepEqual(readNumber("0x10"), { kind: "invalid" });
  assert.deepEqual(readNumber("north"), { kind: "invalid" });
});

test("I20: an empty required field is a reason, an empty altitude is absent", () => {
  assert.deepEqual(readFix("", "1", ""), {
    ok: false,
    problem: "latitudeMissing",
  });
  assert.deepEqual(readFix("1", " ", ""), {
    ok: false,
    problem: "longitudeMissing",
  });
  assert.deepEqual(readFix("91", "1", ""), {
    ok: false,
    problem: "latitudeInvalid",
  });
  assert.deepEqual(readFix("1", "2", "high"), {
    ok: false,
    problem: "altitudeInvalid",
  });
  assert.deepEqual(readFix("51.5", "-0.12", ""), {
    ok: true,
    latitude: 51.5,
    longitude: -0.12,
    altitude: null,
  });
  assert.deepEqual(readFix("0", "0", "0"), {
    ok: true,
    latitude: 0,
    longitude: 0,
    altitude: 0,
  });
});
