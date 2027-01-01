import assert from "node:assert/strict";
import test from "node:test";

import {
  distance,
  fit,
  pan,
  scaleBar,
  settle,
  toEarth,
  toScreen,
  zoomAt,
} from "./view.ts";

const size = { width: 398, height: 360 };
const berlin = { latitude: 52.52, longitude: 13.405 };
const tokyo = { latitude: 35.68, longitude: 139.77 };
const view = { ...berlin, zoom: 9 };

const near = (a, b, limit = 1e-6) =>
  assert.ok(Math.abs(a - b) < limit, `${a} is not ${b}`);

test("the middle of the view is the middle of the map", () => {
  const at = toScreen(berlin, view, size);
  near(at.x, 199);
  near(at.y, 180);
});

test("a pixel and its point are the same place", () => {
  const point = toEarth({ x: 30, y: 300 }, view, size);
  const back = toScreen(point, view, size);
  near(back.x, 30);
  near(back.y, 300);
});

test("the map follows the finger", () => {
  const moved = pan(view, 50, -20, size);
  const at = toScreen(berlin, moved, size);
  near(at.x, 249, 0.01);
  near(at.y, 160, 0.01);
});

test("the point under the finger stays when the map comes closer", () => {
  const at = { x: 80, y: 90 };
  const before = toEarth(at, view, size);
  const after = toEarth(at, zoomAt(view, 1.5, at, size), size);
  near(before.latitude, after.latitude, 1e-4);
  near(before.longitude, after.longitude, 1e-4);
});

test("no gap shows above the north", () => {
  const top = settle({ latitude: 85, longitude: 0, zoom: 2 }, size);
  const edge = toScreen({ latitude: 85.05, longitude: 0 }, top, size);
  assert.ok(edge.y <= 0.5);
});

test("a place across the date line is near", () => {
  const fiji = { latitude: -18, longitude: 179.5, zoom: 5 };
  const at = toScreen({ latitude: -18, longitude: -179.5 }, fiji, size);
  assert.ok(at.x > 199 && at.x < 260);
});

test("a view holds every point, also over the date line", () => {
  for (const points of [
    [berlin, tokyo],
    [
      { latitude: -18, longitude: 178 },
      { latitude: -14, longitude: -171 },
    ],
  ]) {
    const all = fit(points, size);
    for (const point of points) {
      const at = toScreen(point, all, size);
      assert.ok(at.x > 0 && at.x < size.width, `x ${at.x}`);
      assert.ok(at.y > 0 && at.y < size.height, `y ${at.y}`);
    }
  }
  assert.equal(fit([], size), null);
});

test("distances are those of the ground", () => {
  near(distance(berlin, tokyo), 8918, 15);
});

test("the scale is a round number that fits", () => {
  const { kilometers, width } = scaleBar(view);
  assert.equal(kilometers, 10);
  assert.ok(width > 30 && width <= 88);
});
