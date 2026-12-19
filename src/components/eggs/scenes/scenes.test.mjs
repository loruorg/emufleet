import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

import { build } from "./build.ts";
import { GlyphFall, GRAVITY_DURATION } from "./gravity.ts";
import { honeycomb } from "./honeycomb.ts";
import { jellybean } from "./jellybean.ts";
import { kitkat } from "./kitkat.ts";
import { konami } from "./konami.ts";
import { lollipop } from "./lollipop.ts";
import { MARK_SLABS, markText } from "./mark.ts";
import { marshmallow } from "./marshmallow.ts";
import { matrix } from "./matrix.ts";
import { oreo } from "./oreo.ts";
import { pie } from "./pie.ts";

const SCENES = {
  build,
  konami,
  matrix,
  lollipop,
  kitkat,
  marshmallow,
  jellybean,
  honeycomb,
  pie,
  oreo,
};

/** The phone window, a narrow one, a tiny one, and degenerate sizes. */
const SIZES = [
  [59, 54],
  [44, 40],
  [12, 6],
  [1, 1],
  [0, 5],
  [5, 0],
];

function times(duration) {
  const out = [];
  for (let t = 0; t <= duration + 400; t += 250) out.push(t);
  return out;
}

function assertShape(frame, cols, rows, label) {
  assert.equal(frame.cols, cols, `${label}: cols`);
  assert.equal(frame.rows, rows, `${label}: rows`);
  assert.equal(frame.tone.length, cols * rows, `${label}: tones`);
  const lines = frame.text.split("\n");
  assert.equal(
    rows === 0 ? 1 : lines.length,
    rows === 0 ? 1 : rows,
    `${label}: lines`,
  );
  if (rows > 0) {
    for (const line of lines) {
      assert.equal(line.length, cols, `${label}: line width`);
    }
  }
  for (const tone of frame.tone)
    assert.ok(tone >= 0 && tone <= 5, `${label}: tone ${tone}`);
}

for (const [name, scene] of Object.entries(SCENES)) {
  test(`${name}: every frame has the exact grid size and never throws`, () => {
    assert.ok(
      scene.duration >= 5000 && scene.duration <= 20000,
      "5 to 20 seconds",
    );
    assert.ok(scene.still >= 0 && scene.still <= scene.duration);
    for (const [cols, rows] of SIZES) {
      const run = scene.create(3);
      for (const t of times(scene.duration)) {
        assertShape(
          run(t, cols, rows),
          cols,
          rows,
          `${name} ${cols}x${rows} t=${t}`,
        );
      }
    }
  });

  test(`${name}: the same seed gives the same frames, however often drawn`, () => {
    const dense = scene.create(42);
    const sparse = scene.create(42);
    const checkpoints = new Set([1200, 3100, Math.floor(scene.duration * 0.8)]);
    for (let t = 0; t <= scene.duration; t += 100) {
      const a = dense(t, 59, 54);
      if (checkpoints.has(t)) {
        const b = sparse(t, 59, 54);
        assert.equal(a.text, b.text, `${name} t=${t}`);
        assert.deepEqual([...a.tone], [...b.tone], `${name} tones t=${t}`);
      }
    }
    // A fresh run that jumps straight to a late time agrees as well.
    const late = Math.floor(scene.duration * 0.8);
    assert.equal(
      scene.create(42)(late, 59, 54).text,
      sparse(late, 59, 54).text,
    );
  });

  test(`${name}: a frame is drawn, not blank, in the middle of the scene`, () => {
    const frame = scene.create(5)(scene.still, 59, 54);
    assert.ok(frame.text.replace(/[\s]/g, "").length > 40, name);
  });

  test(`${name}: time going backwards or missing does not throw`, () => {
    const run = scene.create(9);
    run(4000, 30, 20);
    assertShape(run(1000, 30, 20), 30, 20, `${name} back`);
    assertShape(run(Number.NaN, 30, 20), 30, 20, `${name} NaN`);
    assertShape(run(-50, 30, 20), 30, 20, `${name} negative`);
  });
}

test("a different seed changes the seeded scenes", () => {
  for (const scene of [matrix, jellybean, marshmallow, build]) {
    assert.notEqual(
      scene.create(1)(4000, 59, 54).text,
      scene.create(2)(4000, 59, 54).text,
    );
  }
});

test("the mark matches the logo geometry", () => {
  const geometry = JSON.parse(
    readFileSync(
      new URL("../../icons/logo-geometry.json", import.meta.url),
      "utf8",
    ),
  );
  assert.deepEqual(MARK_SLABS, geometry.slabs);
  const lines = markText(12);
  assert.equal(lines.length, 12);
  assert.ok(lines.every((line) => line.length <= 18));
  assert.ok(lines.join("").includes("|"));
});

const PAGE = Array.from({ length: 300 }, (_, i) => ({
  x: (i % 40) * 9,
  y: 60 + Math.floor(i / 40) * 22,
  width: 8,
  height: 12,
}));

test("glyph gravity starts and ends with every glyph at home", () => {
  const fall = new GlyphFall(PAGE, 430, 880, 7);
  const start = fall.at(0);
  const end = fall.at(GRAVITY_DURATION);
  PAGE.forEach((glyph, i) => {
    assert.ok(
      Math.abs(start[i].x - glyph.x) < 1 && Math.abs(start[i].y - glyph.y) < 1,
    );
    assert.ok(Math.abs(end[i].x - glyph.x) < 1e-6, `x ${i}`);
    assert.ok(Math.abs(end[i].y - glyph.y) < 1e-6, `y ${i}`);
    assert.ok(Math.abs(end[i].angle) < 1e-9, `angle ${i}`);
  });
});

test("glyph gravity piles glyphs on the floor and inside the walls", () => {
  const fall = new GlyphFall(PAGE, 430, 880, 7);
  for (let t = 0; t <= GRAVITY_DURATION; t += 50) {
    for (const [i, at] of fall.at(t).entries()) {
      assert.ok(
        Number.isFinite(at.x) &&
          Number.isFinite(at.y) &&
          Number.isFinite(at.angle),
      );
      assert.ok(at.y + PAGE[i].height <= 880 + 1e-6, `below the floor at ${t}`);
      assert.ok(
        at.x >= -1 && at.x + PAGE[i].width <= 431,
        `outside the walls at ${t}`,
      );
    }
  }
  const piled = fall
    .at(4300)
    .map((at) => at.y)
    .sort((a, b) => a - b);
  assert.ok(
    piled[Math.floor(piled.length / 2)] > 880 * 0.8,
    "the pile sits low",
  );
  assert.ok(piled[0] > 400, "no glyph stays up in the text");
});

test("glyph gravity is deterministic for a seed", () => {
  const a = new GlyphFall(PAGE, 430, 880, 11).at(2500);
  const b = new GlyphFall(PAGE, 430, 880, 11);
  b.at(900);
  assert.deepEqual(b.at(2500), a);
  assert.notDeepEqual(new GlyphFall(PAGE, 430, 880, 12).at(2500), a);
});
