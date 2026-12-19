import assert from "node:assert/strict";
import test from "node:test";

import { requestDownloadCancellation } from "./download-cancellation.ts";

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

function harness() {
  let job = {
    attempt: 1,
    terminal: false,
    cancelling: false,
    cancelError: null,
    phase: "download",
  };
  let requests = 0;
  const native = deferred();
  const actions = {
    read: () => job,
    write: (_pkg, next) => {
      job = next;
    },
    request: () => {
      requests += 1;
      return native.promise;
    },
  };
  return {
    actions,
    native,
    get job() {
      return job;
    },
    set job(next) {
      job = next;
    },
    get requests() {
      return requests;
    },
  };
}

test("repeated cancellation requests share the immediate pending state", async () => {
  const run = harness();
  const first = requestDownloadCancellation("image", run.actions);
  assert.equal(run.job.cancelling, true);
  await requestDownloadCancellation("image", run.actions);
  assert.equal(run.requests, 1);
  run.native.resolve(true);
  await first;
  assert.equal(run.job.terminal, false);
  assert.equal(run.job.cancelling, true);
});

test("a genuine request failure restores cancellation and reports its cause", async () => {
  const run = harness();
  const pending = requestDownloadCancellation("image", run.actions);
  run.native.reject(new Error("Transport unavailable"));
  await pending;
  assert.equal(run.job.cancelling, false);
  assert.equal(run.job.cancelError, "Error: Transport unavailable");
  await requestDownloadCancellation("image", run.actions);
  assert.equal(run.requests, 2);
});

test("completion wins a race with a failed cancellation request", async () => {
  const run = harness();
  const pending = requestDownloadCancellation("image", run.actions);
  const completed = {
    ...run.job,
    terminal: true,
    cancelling: false,
    phase: "done",
  };
  run.job = completed;
  run.native.reject(new Error("Already completed"));
  await pending;
  assert.equal(run.job, completed);
});

test("a late request failure cannot modify a restarted package", async () => {
  const run = harness();
  const pending = requestDownloadCancellation("image", run.actions);
  const restarted = { ...run.job, attempt: 2, cancelling: false };
  run.job = restarted;
  run.native.reject(new Error("Previous request failed"));
  await pending;
  assert.equal(run.job, restarted);
});

test("a package that is no longer running remains retryable without a false outcome", async () => {
  const run = harness();
  const pending = requestDownloadCancellation("image", run.actions);
  run.native.resolve(false);
  await pending;
  assert.equal(run.job.cancelling, false);
  assert.equal(run.job.terminal, false);
  assert.equal(run.job.cancelError, null);
});

test("terminal and absent jobs never send a cancellation request", async () => {
  const run = harness();
  run.job = { ...run.job, terminal: true };
  await requestDownloadCancellation("image", run.actions);
  await requestDownloadCancellation("missing", {
    ...run.actions,
    read: () => undefined,
  });
  assert.equal(run.requests, 0);
});
