import assert from "node:assert/strict";
import test from "node:test";

import { EMPTY_TRACE, nextTrace, TRACE_LIMIT } from "./route-trace.ts";

const tick = (index, change = {}) => ({
  deviceId: "dev-1",
  routeId: 1,
  state: "playing",
  index,
  total: 5000,
  elapsedSeconds: index,
  totalSeconds: 5000,
  latitude: index / 1000,
  longitude: 0,
  altitude: null,
  bearingDegrees: 0,
  speedMps: 10,
  speedKnots: 19.4,
  lap: 0,
  speedMultiplier: 1,
  error: null,
  ...change,
});

const play = (events, start = EMPTY_TRACE) =>
  events.reduce((trace, event, n) => nextTrace(trace, event, n), start);

test("consecutive fixes draw one line and only the first is a jump", () => {
  const trace = play([tick(0), tick(1), tick(2)]);
  assert.deepEqual(
    trace.points.map((point) => point.jump),
    [true, false, false],
  );
  assert.equal(trace.last.index, 2);
  assert.equal(trace.routeId, 1);
});

test("a seek breaks the line and the marker jumps", () => {
  const trace = play([tick(0), tick(1), tick(40), tick(41)]);
  assert.deepEqual(
    trace.points.map((point) => point.jump),
    [true, false, true, false],
  );
});

test("a new lap, a new route or sample 0 starts a new trace", () => {
  const before = play([tick(0), tick(1), tick(2)]);
  assert.equal(nextTrace(before, tick(3, { lap: 1 }), 9).points.length, 1);
  assert.equal(nextTrace(before, tick(3, { routeId: 2 }), 9).points.length, 1);
  assert.equal(nextTrace(before, tick(0), 9).points.length, 1);
});

test("an event for the sample already shown moves nothing", () => {
  const before = play([tick(0), tick(1)]);
  const after = nextTrace(before, tick(1, { state: "finished" }), 50);
  assert.equal(after.points.length, 2);
  assert.equal(after.last.state, "finished");
  assert.equal(after.lastAt, 50);
});

test("a fix that was not delivered adds no point and is reported", () => {
  const before = play([tick(0), tick(1)]);
  const failed = nextTrace(before, tick(2, { error: "KO" }), 9);
  assert.equal(failed.points.length, 2);
  assert.equal(failed.error, "KO");
  assert.equal(failed.last.index, 1, "the marker stays where the device is");
  const next = nextTrace(failed, tick(3), 10);
  assert.equal(next.error, null);
  assert.equal(next.points.at(-1).jump, true, "sample 2 never arrived");
});

test("the trace keeps at most its limit, newest last", () => {
  const events = Array.from({ length: TRACE_LIMIT + 50 }, (_, n) => tick(n));
  const trace = play(events);
  assert.equal(trace.points.length, TRACE_LIMIT);
  assert.equal(trace.points.at(-1).latitude, (TRACE_LIMIT + 49) / 1000);
});
