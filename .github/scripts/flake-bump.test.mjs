import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

import { bump, sri } from "./flake-bump.mjs";

const HEX = "9b2be4db04718ae5859b0c049d66698ef8fd1c7e755a57df66ccb789f239d5c5";

test("hex becomes Nix's SRI form", () => {
  assert.equal(sri(HEX), "sha256-myvk2wRxiuWFmwwEnWZpjvj9HH51WlffZsy3ifI51cU=");
  assert.throws(() => sri("abc"), /Not a SHA-256/);
});

test("only the release line changes", () => {
  const flake = 'x = 1;\n      release = { version = "0.1.0"; hash = "sha256-old"; };\ny = 2;\n';
  assert.equal(
    bump(flake, "0.2.0", HEX),
    `x = 1;\n      release = { version = "0.2.0"; hash = "${sri(HEX)}"; };\ny = 2;\n`,
  );
  assert.throws(() => bump("nothing", "0.2.0", HEX), /no release line/);
  assert.throws(() => bump(flake, "0.2", HEX), /Not a version/);
});

test("the repository's flake.nix has the release line", () => {
  const flake = readFileSync(new URL("../../flake.nix", import.meta.url), "utf8");
  assert.match(bump(flake, "9.9.9", HEX), /release = \{ version = "9\.9\.9";/);
});
