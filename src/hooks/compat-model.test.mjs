import assert from "node:assert/strict";
import test from "node:test";

import {
  asFailure,
  dropApp,
  isFailure,
  mergeApps,
  nameOfFile,
  newFailure,
  openApps,
  putApp,
} from "./compat-model.ts";

const app = (id, addedAt, change = {}) => ({
  id,
  name: id,
  addedAt,
  state: "stopped",
  failure: null,
  ...change,
});

const crash = {
  kind: "crashed",
  message: "It stopped.",
  abi: null,
  detail: "java.lang.IllegalStateException",
};

const NONE = new Set();

test("a new app lands at the end, by the time it was added", () => {
  const list = putApp([app("a", 1), app("b", 5)], app("c", 9));
  assert.deepEqual(
    list.map((entry) => entry.id),
    ["a", "b", "c"],
  );
});

test("an event that says nothing new keeps the list", () => {
  const before = [app("a", 1)];
  assert.equal(putApp(before, app("a", 1)), before);
  assert.notEqual(putApp(before, app("a", 1, { state: "running" })), before);
});

test("a removed app goes, an unknown id changes nothing", () => {
  const before = [app("a", 1), app("b", 2)];
  assert.equal(dropApp(before, "x"), before);
  assert.deepEqual(
    dropApp(before, "a").map((entry) => entry.id),
    ["b"],
  );
});

test("a read keeps the objects of apps that did not change", () => {
  const before = [app("a", 1), app("b", 2)];
  assert.equal(mergeApps(before, [app("a", 1), app("b", 2)], NONE), before);
  const after = mergeApps(
    before,
    [app("a", 1), app("b", 2, { state: "running" })],
    NONE,
  );
  assert.equal(after[0], before[0]);
  assert.equal(after[1].state, "running");
});

test("an event during a read wins over the answer", () => {
  const live = [app("a", 1, { state: "running" }), app("new", 3)];
  const after = mergeApps(
    live,
    [app("a", 1), app("gone", 2)],
    new Set(["a", "new", "gone"]),
  );
  assert.deepEqual(
    after.map((entry) => [entry.id, entry.state]),
    [
      ["a", "running"],
      ["new", "stopped"],
    ],
  );
});

test("a failure counts once", () => {
  const running = app("a", 1, { state: "running" });
  const failed = app("a", 1, { failure: crash });
  assert.equal(newFailure(running, failed), crash);
  assert.equal(newFailure(failed, failed), null);
  assert.equal(newFailure(running, running), null);
});

test("the same crash after a second start counts again", () => {
  const again = app("a", 1, { state: "starting", failure: crash });
  assert.equal(newFailure(again, app("a", 1, { failure: crash })), crash);
});

test("the failures of a first read and of a cancel stay quiet", () => {
  assert.equal(newFailure(undefined, app("a", 1, { failure: crash })), null);
  const cancelled = { ...crash, kind: "cancelled" };
  assert.equal(
    newFailure(app("a", 1), app("a", 1, { failure: cancelled })),
    null,
  );
});

test("a tapped app counts as open before the backend says so", () => {
  const apps = [
    app("runs", 1, { state: "running" }),
    app("starts", 2, { state: "starting" }),
    app("tapped", 3),
    app("ends", 4, { state: "running" }),
    app("closing", 5, { state: "closing" }),
    app("idle", 6),
  ];
  assert.deepEqual(
    openApps(apps, { tapped: "open", ends: "close" }).map(({ id }) => id),
    ["runs", "starts", "tapped"],
  );
});

test("each rejection becomes a failure", () => {
  assert.equal(asFailure(crash).kind, "crashed");
  assert.equal(asFailure("no").message, "no");
  assert.equal(asFailure(new Error("no")).kind, "other");
  assert.equal(asFailure({ kind: "surprise", message: "x" }).kind, "other");
});

test("an answer is an app or a failure", () => {
  assert.equal(isFailure(crash), true);
  assert.equal(isFailure({ app: app("a", 1), outcome: "added" }), false);
});

test("a file name becomes a name", () => {
  assert.equal(
    nameOfFile("/tmp/org.example.notes_4.apk"),
    "org.example.notes_4",
  );
  assert.equal(nameOfFile("C:\\Users\\me\\Chess.XAPK"), "Chess");
});
