import assert from "node:assert/strict";
import test from "node:test";

import { createLatestWriter } from "./latest-write.ts";

/** A write the test ends by hand, that records what it was sent. */
function gate() {
  const sent = [];
  const open = [];
  let inFlight = 0;
  let most = 0;
  const write = (key, value) =>
    new Promise((resolve, reject) => {
      inFlight += 1;
      most = Math.max(most, inFlight);
      sent.push([key, value]);
      open.push({
        resolve: (result) => {
          inFlight -= 1;
          resolve(result);
        },
        reject: (error) => {
          inFlight -= 1;
          reject(error);
        },
      });
    });
  return { write, sent, open, most: () => most };
}

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

test("values that come during a write wait, and only the newest is sent", async () => {
  const device = gate();
  const writer = createLatestWriter(device.write, 0);
  const first = writer.send("a", 1);
  await tick();
  const second = writer.send("a", 2);
  const third = writer.send("a", 3);
  assert.deepEqual(device.sent, [["a", 1]]);

  device.open[0].resolve("one");
  assert.deepEqual(await first, { ok: true, value: "one" });
  await tick();
  assert.deepEqual(device.sent, [
    ["a", 1],
    ["a", 3],
  ]);

  device.open[1].resolve("three");
  assert.deepEqual(await second, { ok: true, value: "three" });
  assert.deepEqual(await third, { ok: true, value: "three" });
  assert.equal(device.most(), 1, "one write in flight for a key");
});

test("a failed write settles every value it carried", async () => {
  const device = gate();
  const writer = createLatestWriter(device.write, 0);
  const sent = writer.send("a", 1);
  await tick();
  device.open[0].reject(new Error("refused"));
  const settled = await sent;
  assert.equal(settled.ok, false);
  assert.equal(settled.error.message, "refused");
});

test("two keys write side by side", async () => {
  const device = gate();
  const writer = createLatestWriter(device.write, 0);
  void writer.send("a", 1);
  void writer.send("b", 1);
  await tick();
  assert.deepEqual(device.sent, [
    ["a", 1],
    ["b", 1],
  ]);
});

test("the gap holds the next write back", async () => {
  const device = gate();
  const writer = createLatestWriter(device.write, 40);
  const first = writer.send("a", 1);
  await tick();
  device.open[0].resolve("one");
  await first;
  void writer.send("a", 2);
  await tick();
  assert.equal(device.sent.length, 1, "inside the gap");
  await new Promise((resolve) => setTimeout(resolve, 60));
  assert.equal(device.sent.length, 2, "after the gap");
});
