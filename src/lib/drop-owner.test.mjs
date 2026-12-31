import assert from "node:assert/strict";
import test from "node:test";

import { dropOwner } from "./drop-owner.ts";

const on = (...screens) => screens.map((screen) => ({ screen }));

test("a file goes to the apps on every tab", () => {
  for (const tab of ["apps", "fleet", "create", "connect", "settings"])
    assert.equal(dropOwner(tab, [], 0), "apps");
  assert.equal(dropOwner("fleet", [], 1), "apps");
});

test("an open emulator takes the file, also under its own screens", () => {
  assert.equal(dropOwner("fleet", on("device"), 1), "devices");
  assert.equal(dropOwner("fleet", on("device", "section"), 1), "devices");
  assert.equal(
    dropOwner("fleet", on("device", "section", "apps.package"), 1),
    "devices",
  );
});

test("several selected emulators take the file", () => {
  assert.equal(dropOwner("fleet", [], 2), "devices");
});

test("an emulator open on a hidden tab does not count", () => {
  assert.equal(dropOwner("apps", on("compat.app"), 1), "apps");
  assert.equal(dropOwner("settings", [], 3), "apps");
});
