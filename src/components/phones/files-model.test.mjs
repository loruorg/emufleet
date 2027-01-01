import assert from "node:assert/strict";
import test from "node:test";

import { isPhoto, pathProblem, withAdded } from "./files-model.ts";

test("a picture is a photo, and any other file a download", () => {
  const files = withAdded([], ["/home/me/Sea.JPG", "C:\\docs\\bill.pdf"], 5);
  assert.deepEqual(
    files.map((file) => file.path),
    ["/sdcard/DCIM/Camera/Sea.JPG", "/sdcard/Download/bill.pdf"],
  );
  assert.equal(files[1].file, "C:\\docs\\bill.pdf");
  assert.equal(isPhoto(files[0]), true);
  assert.equal(isPhoto(files[1]), false);
});

test("two files with one name both stay", () => {
  const files = withAdded([], ["/a/x.png", "/b/x.png", "/c/x.png"], 5);
  assert.deepEqual(
    files.map((file) => file.path.split("/").at(-1)),
    ["x.png", "x (2).png", "x (3).png"],
  );
});

test("a path of a phone is whole and its own", () => {
  const others = [{ path: "/proc/version", text: "" }];
  assert.equal(pathProblem("sdcard/x", []), "start");
  assert.equal(pathProblem("/sdcard/", []), "folder");
  assert.equal(pathProblem("/sdcard/../x", []), "folder");
  assert.equal(pathProblem("/proc/version", others), "taken");
  assert.equal(pathProblem("/proc/cpuinfo", others), null);
});
