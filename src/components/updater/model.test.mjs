import assert from "node:assert/strict";
import test from "node:test";

import {
  afterCheck,
  fraction,
  installsInPlace,
  noticeVisible,
  updateOf,
} from "./model.ts";

const update = (version = "0.2.0", install = { kind: "inPlace" }) => ({
  version,
  currentVersion: "0.1.0",
  date: null,
  notes: null,
  install,
  releaseUrl: `https://github.com/loruorg/emufleet/releases/tag/v${version}`,
});

test("a check answers available or current", () => {
  assert.deepEqual(afterCheck(null), { phase: "current" });
  const found = update();
  assert.deepEqual(afterCheck(found), { phase: "available", update: found });
});

test("the fraction needs a known size and stays in 0..1", () => {
  assert.equal(fraction(null), null);
  assert.equal(fraction({ downloaded: 10, total: null }), null);
  assert.equal(fraction({ downloaded: 10, total: 0 }), null);
  assert.equal(fraction({ downloaded: 25, total: 100 }), 0.25);
  assert.equal(fraction({ downloaded: 120, total: 100 }), 1);
});

test("Later hides one version, not a newer one", () => {
  const available = { phase: "available", update: update("0.2.0") };
  assert.equal(noticeVisible(available, null), true);
  assert.equal(noticeVisible(available, "0.2.0"), false);
  const newer = { phase: "available", update: update("0.3.0") };
  assert.equal(noticeVisible(newer, "0.2.0"), true);
});

test("a started download stays in view", () => {
  const u = update();
  for (const state of [
    { phase: "downloading", update: u, progress: null },
    { phase: "ready", update: u },
    { phase: "restarting", update: u },
  ]) {
    assert.equal(noticeVisible(state, "0.2.0"), true, state.phase);
  }
});

test("a failed check is quiet; a failed download shows", () => {
  const check = { phase: "failed", step: "check", error: "x", update: null };
  assert.equal(noticeVisible(check, null), false);
  const download = {
    phase: "failed",
    step: "download",
    error: "x",
    update: update(),
  };
  assert.equal(noticeVisible(download, null), true);
  assert.equal(noticeVisible(download, "0.2.0"), false);
});

test("nothing to show without an update", () => {
  for (const phase of ["idle", "checking", "current"]) {
    assert.equal(noticeVisible({ phase }, null), false, phase);
    assert.equal(updateOf({ phase }), null, phase);
  }
});

test("only an in-place copy installs", () => {
  assert.equal(installsInPlace(update()), true);
  assert.equal(
    installsInPlace(update("0.2.0", { kind: "manual", reason: "portable" })),
    false,
  );
});
