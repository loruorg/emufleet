import assert from "node:assert/strict";
import test from "node:test";

import {
  KeySequence,
  KONAMI,
  RepeatPress,
  ShakeDetector,
} from "./detectors.ts";

const CODE = [
  "ArrowUp",
  "ArrowUp",
  "ArrowDown",
  "ArrowDown",
  "ArrowLeft",
  "ArrowRight",
  "ArrowLeft",
  "ArrowRight",
  "b",
  "a",
];

function type(sequence, keys, from = 0, gap = 100) {
  return keys.map((key, i) => sequence.push(key, from + i * gap));
}

test("the Konami code matches only on its last key", () => {
  const hits = type(new KeySequence(KONAMI), CODE);
  assert.deepEqual(hits, [...Array(9).fill(false), true]);
});

test("the Konami code survives a stray repeat of the first key", () => {
  const hits = type(new KeySequence(KONAMI), ["ArrowUp", ...CODE]);
  assert.equal(hits.at(-1), true);
});

test("a wrong key or a long pause starts the code again", () => {
  const sequence = new KeySequence(KONAMI);
  assert.ok(
    !type(sequence, [...CODE.slice(0, 5), "x", ...CODE.slice(5)]).at(-1),
  );
  const slow = new KeySequence(KONAMI, 1500);
  const hits = CODE.map((key, i) => slow.push(key, i === 5 ? 9000 : i * 100));
  assert.ok(!hits.includes(true));
});

test("normal arrow navigation never completes the code", () => {
  const sequence = new KeySequence(KONAMI);
  const keys = Array.from(
    { length: 400 },
    (_, i) =>
      ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Enter"][i % 5],
  );
  assert.ok(!type(sequence, keys).includes(true));
});

test("three presses inside the window trigger once", () => {
  const press = new RepeatPress(3, 1200);
  assert.deepEqual(
    [0, 300, 600, 900].map((t) => press.push(t)),
    [false, false, true, false],
  );
  const slow = new RepeatPress(3, 1200);
  assert.deepEqual(
    [0, 700, 1400, 2100].map((t) => slow.push(t)),
    [false, false, false, false],
  );
});

function drag(detector, points) {
  return points.map(([x, y, t]) => detector.push(x, y, t));
}

test("four fast reversals of a drag are a shake", () => {
  const points = [];
  for (let i = 0; i <= 5; i += 1) {
    // Out and back by 60px every 150ms, with points between.
    for (let k = 0; k < 6; k += 1) {
      const x = i % 2 === 0 ? k * 10 : 60 - k * 10;
      points.push([x, 100, i * 150 + k * 25]);
    }
  }
  assert.ok(drag(new ShakeDetector(), points).includes(true));
});

test("slow, small or one-way drags are not a shake", () => {
  const slow = [];
  for (let i = 0; i <= 5; i += 1) {
    slow.push([i % 2 === 0 ? 0 : 60, 0, i * 600]);
  }
  assert.ok(!drag(new ShakeDetector(), slow).includes(true));

  const small = [];
  for (let i = 0; i <= 12; i += 1)
    small.push([i % 2 === 0 ? 0 : 10, 0, i * 50]);
  assert.ok(!drag(new ShakeDetector(), small).includes(true));

  const straight = Array.from({ length: 50 }, (_, i) => [
    i * 12,
    i * 3,
    i * 16,
  ]);
  assert.ok(!drag(new ShakeDetector(), straight).includes(true));
});
