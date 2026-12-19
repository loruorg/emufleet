import assert from "node:assert/strict";
import test from "node:test";

import { createChannel } from "./device-channel.ts";

/** Advance the clock one interval at a time, letting each read settle. */
async function advance(t, intervals, intervalMs = 1000) {
  for (let i = 0; i < intervals; i += 1) {
    t.mock.timers.tick(intervalMs);
    await new Promise((resolve) => setImmediate(resolve));
  }
}

function counting(intervalMs) {
  let reads = 0;
  const channel = createChannel(async () => {
    reads += 1;
    return reads;
  }, intervalMs);
  return { channel, reads: () => reads };
}

test("the poll keeps running while one subscriber is left (I6)", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const { channel, reads } = counting(1000);

  const leaveSummary = channel.subscribe("dev", () => {});
  const leaveBody = channel.subscribe("dev", () => {});
  channel.arm("dev", true);
  await advance(t, 0);
  const first = reads();

  // The body closes; the summary row still shows the reading.
  leaveBody();
  await advance(t, 3);
  assert.equal(reads(), first + 3);

  // The last subscriber leaves: the poll stops.
  leaveSummary();
  await advance(t, 3);
  assert.equal(reads(), first + 3);
});

test("a device that is not armed is never polled", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const { channel, reads } = counting(1000);
  channel.subscribe("dev", () => {});
  await advance(t, 5);
  assert.equal(reads(), 0);

  channel.arm("dev", true);
  channel.arm("dev", false);
  await advance(t, 0);
  const settled = reads();
  await advance(t, 5);
  assert.equal(reads(), settled);
  assert.equal(channel.snapshot("dev").phase, "idle");
});

test("a subscriber that arrives after arming starts the poll", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const { channel, reads } = counting(1000);
  channel.arm("dev", true);
  await advance(t, 0);
  const first = reads();
  await advance(t, 2);
  assert.equal(reads(), first);

  channel.subscribe("dev", () => {});
  await advance(t, 2);
  assert.equal(reads(), first + 2);
});
