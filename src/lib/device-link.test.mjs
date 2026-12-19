import assert from "node:assert/strict";
import test from "node:test";

import { looksLikeLink } from "./device-link.ts";

test("web links and deep links can be opened", () => {
  for (const link of [
    "https://example.com",
    " https://example.com/a?b=1 ",
    "myapp://product/42",
    "geo:37.7,-122.4",
    "tel:+15550100",
  ]) {
    assert.ok(looksLikeLink(link), link);
  }
});

test("text that is not one link cannot", () => {
  for (const text of [
    "",
    "example.com",
    "/sdcard/a.png",
    "https://a b",
    "myapp:",
    "1http://x",
  ]) {
    assert.ok(!looksLikeLink(text), text);
  }
});
