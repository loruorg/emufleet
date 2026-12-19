import assert from "node:assert/strict";
import test from "node:test";

import { renderCask } from "./update-cask.mjs";

const A = "a".repeat(64);
const B = "b".repeat(64);
const downloads = (assets) => ({
  version: "0.1.0",
  tag: "v0.1.0",
  date: "2026-12-20",
  assets,
});
const dmg = (arch, file, sha256) => ({
  os: "macos",
  arch,
  kind: "dmg",
  name: `EmuFleet_0.1.0_${file}.dmg`,
  size: 1,
  sha256,
  url: `https://github.com/loruorg/emufleet/releases/download/v0.1.0/EmuFleet_0.1.0_${file}.dmg`,
});

test("the cask names both DMGs and their sums", () => {
  const cask = renderCask(
    downloads([dmg("arm64", "aarch64", A), dmg("x64", "x64", B)]),
  );
  assert.ok(cask.startsWith('cask "emufleet" do\n'));
  assert.ok(cask.includes('version "0.1.0"'));
  assert.ok(cask.includes(`sha256 arm:   "${A}",\n         intel: "${B}"`));
  assert.ok(
    cask.includes(
      'url "https://github.com/loruorg/emufleet/releases/download/v#{version}/EmuFleet_#{version}_#{arch}.dmg"',
    ),
  );
  assert.ok(cask.includes("strategy :github_latest"));
  assert.ok(cask.includes('"~/Library/Application Support/emufleet",'));
  assert.ok(cask.includes('"~/Library/Preferences/com.emufleet.desktop.plist",'));
  assert.ok(cask.endsWith("  ]\nend\n"));
});

test("a release without both DMGs writes nothing", () => {
  assert.throws(
    () => renderCask(downloads([dmg("arm64", "aarch64", A)])),
    /no EmuFleet_0\.1\.0_x64\.dmg/,
  );
  assert.throws(
    () => renderCask({ ...downloads([]), version: "../evil" }),
    /no release version/,
  );
});
