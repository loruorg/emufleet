import assert from "node:assert/strict";
import test from "node:test";

import { importJob, isLoadable, snapshotBytes } from "./snapshot.ts";

const snapshot = (change = {}) => ({
  name: "signed-in",
  isQuickboot: false,
  source: "disk",
  sizeBytes: 1000,
  createdAt: null,
  vmSizeBytes: null,
  vmClock: null,
  screenshotPath: null,
  hasRam: true,
  hasDiskState: true,
  diskStateBytes: 24,
  ...change,
});

test("a snapshot without its RAM or its disk part cannot load", () => {
  assert.equal(isLoadable(snapshot()), true);
  assert.equal(isLoadable(snapshot({ hasRam: false })), false);
  assert.equal(isLoadable(snapshot({ hasDiskState: false })), false);
  // Unknown is not broken.
  assert.equal(
    isLoadable(snapshot({ hasRam: null, hasDiskState: null })),
    true,
  );
});

test("the size counts the folder and the disk part", () => {
  assert.equal(snapshotBytes(snapshot()), 1024);
  assert.equal(snapshotBytes(snapshot({ diskStateBytes: null })), 1000);
  assert.equal(
    snapshotBytes(snapshot({ sizeBytes: null, vmSizeBytes: 68 })),
    68,
  );
});

test("an import job never collides with a device id", () => {
  assert.equal(importJob("/a/b.emufleetsnap"), "import:/a/b.emufleetsnap");
});
