import assert from "node:assert/strict";
import test from "node:test";

import {
  changeAt,
  joinChanges,
  mergeChanges,
  putPhone,
  shownPhone,
  valueAt,
} from "./phones-model.ts";

const device = {
  battery: { percent: 82, status: "discharging" },
  sensors: [
    { name: "Accelerometer", values: [0, 0, 9.8] },
    { name: "Gyroscope", values: [0, 0, 0] },
  ],
  settings: { global: { adb_enabled: "0" } },
};

test("a change shows at once and leaves the rest", () => {
  const next = mergeChanges(device, { battery: { percent: 20 } });
  assert.deepEqual(next.battery, { percent: 20, status: "discharging" });
  assert.equal(next.sensors, device.sensors);
  assert.equal(device.battery.percent, 82);
});

test("a list is replaced as a whole", () => {
  assert.deepEqual(mergeChanges(device, { sensors: [] }).sensors, []);
});

test("a way back keeps the old value until the backend answers", () => {
  assert.equal(
    mergeChanges(device, { battery: { percent: null } }).battery.percent,
    82,
  );
  assert.equal(mergeChanges(device, { battery: null }).battery.percent, 82);
});

test("of two changes the later one wins", () => {
  assert.deepEqual(
    joinChanges(
      { battery: { percent: 20, status: "charging" } },
      { battery: { percent: null }, region: { locale: "ja-JP" } },
    ),
    {
      battery: { percent: null, status: "charging" },
      region: { locale: "ja-JP" },
    },
  );
});

test("a path finds its value, also in a list", () => {
  assert.equal(valueAt(device, ["battery", "percent"]), 82);
  assert.equal(valueAt(device, ["sensors", "1", "name"]), "Gyroscope");
  assert.equal(valueAt(device, ["web", "user_agent"]), undefined);
});

test("a path makes the change for it", () => {
  assert.deepEqual(changeAt(device, ["battery", "percent"], 5), {
    battery: { percent: 5 },
  });
  assert.deepEqual(changeAt(device, ["settings", "global", "new"], "1"), {
    settings: { global: { new: "1" } },
  });
});

test("a value in a list sends the whole list", () => {
  assert.deepEqual(changeAt(device, ["sensors", "1", "name"], "Gyro"), {
    sensors: [device.sensors[0], { name: "Gyro", values: [0, 0, 0] }],
  });
  assert.deepEqual(changeAt(device, ["sensors", "1", "name"], null), {
    sensors: null,
  });
});

test("a new phone lands at the end, and a gone one gives way", () => {
  const phones = [{ id: "a", createdAt: 1 }];
  const two = putPhone(phones, { id: "b", createdAt: 2 });
  assert.deepEqual(
    two.map((phone) => phone.id),
    ["a", "b"],
  );
  assert.equal(shownPhone(two, "b").id, "b");
  assert.equal(shownPhone(two, "gone").id, "a");
  assert.equal(shownPhone([], "a"), null);
});
