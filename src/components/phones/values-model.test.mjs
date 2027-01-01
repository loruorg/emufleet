import assert from "node:assert/strict";
import test from "node:test";

import { misfits } from "./fits.ts";
import {
  choicesOf,
  groupLeaves,
  isChanged,
  readable,
  readValue,
  sectionsAt,
  unitOf,
  writeValue,
} from "./values-model.ts";

const device = {
  identity: {
    brand: "google",
    manufacturer: "Google",
    model: "Pixel 8",
    device: "shiba",
    product: "shiba",
  },
  build: { fingerprint: "google/shiba/shiba:14/A/1:user/release-keys" },
  screen: { refresh_rate: 120, refresh_rates: [60, 120], cutout: { top: 118 } },
  memory: {
    total_bytes: 8 * 1024 ** 3,
    available_bytes: 1024 ** 3,
    storage_total_bytes: 10,
    storage_free_bytes: 5,
  },
  sensors: [
    { name: "LSM6DSV", type: "android.sensor.gyroscope", values: [0, 0, 0] },
  ],
  features: { "android.hardware.nfc": true },
  settings: { global: { adb_enabled: "0" }, secure: {}, system: {} },
  sim: { state: "ready", operator: "26201", imei: ["490154203237518"] },
  region: { time_zone: "Europe/Berlin" },
  web: {},
};
const phone = { device, country: "DE", changed: ["sensors", "screen.width"] };
const germany = {
  code: "DE",
  timeZones: ["Europe/Berlin"],
  operators: [{ code: "26201", name: "Telekom" }],
};

test("values stand first and each part has its own section", () => {
  const [own, cutout] = sectionsAt(device, ["screen"]);
  assert.deepEqual(
    own.entries.map((entry) => entry.path.join(".")),
    ["screen.refresh_rate", "screen.refresh_rates"],
  );
  assert.deepEqual(cutout.path, ["screen", "cutout"]);
});

test("what a person looks for comes first", () => {
  const sorted = { identity: { android_id: "0", board: "b", model: "m" } };
  const [own] = sectionsAt(sorted, ["identity"]);
  assert.deepEqual(
    own.entries.map((entry) => entry.path.at(-1)),
    ["model", "android_id", "board"],
  );
});

test("an empty list of things is no text", () => {
  const radio = { bluetooth: { is_on: true, paired: [] } };
  const [own] = sectionsAt(radio, ["bluetooth"]);
  assert.deepEqual(
    own.entries.map((entry) => entry.path.at(-1)),
    ["is_on"],
  );
});

test("a sensor is one thing with a screen of its own", () => {
  const [list] = sectionsAt(device, ["sensors"]);
  assert.deepEqual(list.entries, [
    {
      kind: "item",
      path: ["sensors", "0"],
      title: "LSM6DSV",
      note: "android.sensor.gyroscope",
    },
  ]);
  const [one] = sectionsAt(device, ["sensors", "0"]);
  assert.equal(one.entries.length, 3);
});

test("every value is found by a search, also in lists", () => {
  assert.equal(groupLeaves(device, "sensors").length, 3);
});

test("an empty table can still get a name", () => {
  const paths = sectionsAt(device, ["settings"]).map((section) =>
    section.path.join("."),
  );
  assert.deepEqual(paths, [
    "settings.global",
    "settings.secure",
    "settings.system",
  ]);
});

test("a value that follows from the rest is there without a figure", () => {
  const leaves = groupLeaves(device, "web");
  assert.deepEqual(
    leaves.map((leaf) => [leaf.path.at(-1), leaf.value]),
    [["user_agent", undefined]],
  );
});

test("a change of a list marks what is in it", () => {
  assert.equal(isChanged(phone, ["sensors", "0", "name"]), true);
  assert.equal(isChanged(phone, ["screen", "width"]), true);
  assert.equal(isChanged(phone, ["screen", "height"]), false);
});

test("the unit comes from the name", () => {
  assert.equal(unitOf(["battery", "voltage_mv"]), "mV");
  assert.equal(unitOf(["battery", "capacity_mah"]), "mAh");
  assert.equal(unitOf(["battery", "percent"]), "%");
  assert.equal(unitOf(["identity", "brand"]), null);
});

test("large figures also stand in words", () => {
  const leaf = (path, value) => ({ kind: "value", path, value });
  assert.equal(
    readable(leaf(["memory", "total_bytes"], 8 * 1024 ** 3)),
    "8.0 GB",
  );
  assert.equal(
    readable(leaf(["build", "time"], Date.UTC(2024, 1, 5, 10, 30))),
    "2024-02-05 10:30",
  );
  assert.equal(readable(leaf(["identity", "model"], "Pixel")), null);
});

test("what is typed has the type of the old value", () => {
  assert.equal(readValue("42", 1), 42);
  assert.equal(readValue("4,5", 1), 4.5);
  assert.equal(readValue("much", 1), null);
  assert.equal(readValue("", 1), null);
  assert.deepEqual(readValue("60\n\n120", [1]), [60, 120]);
  assert.deepEqual(readValue("a\nb ", ["x"]), ["a", "b"]);
  assert.deepEqual(readValue("", ["x"]), []);
  assert.equal(readValue(" Pixel 9 ", "Pixel 8"), "Pixel 9");
  assert.equal(readValue("  ", "Pixel 8"), null);
  assert.equal(readValue("Mozilla", undefined), "Mozilla");
  assert.equal(writeValue([60, 120]), "60\n120");
});

test("a value with few choices has a list", () => {
  assert.ok(choicesOf(["cameras", "3", "facing"]).includes("front"));
  assert.equal(choicesOf(["identity", "brand"]), null);
});

test("a phone as it came has no note", () => {
  assert.deepEqual(misfits(phone, null, [germany]), []);
});

test("a value that does not fit gets one", () => {
  const other = {
    ...phone,
    changed: ["identity.manufacturer"],
    device: {
      ...device,
      identity: { ...device.identity, manufacturer: "samsung" },
      region: { time_zone: "Asia/Tokyo" },
      sim: { ...device.sim, operator: "44010" },
    },
  };
  assert.deepEqual(
    misfits(other, { maker: "Google", name: "Pixel 8" }, [germany]).map(
      (entry) => entry.path,
    ),
    ["identity.manufacturer", "region.time_zone", "sim.operator"],
  );
});
