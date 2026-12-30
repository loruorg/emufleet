import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const keyFacts = (file) =>
  readFileSync(new URL(`../${file}`, import.meta.url), "utf8")
    .split("## Key facts\n")[1]
    ?.split("\n## ")[0]
    .trim();

test("the README has the key facts of the quickstart", () => {
  const facts = keyFacts("docs/quickstart.md");
  assert.ok(facts, "docs/quickstart.md has a Key facts section");
  assert.equal(keyFacts("README.md"), facts);
});
