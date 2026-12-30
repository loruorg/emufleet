import assert from "node:assert/strict";
import test from "node:test";

import { renderManifest } from "./update-manifest.mjs";

const SHA = "c".repeat(64);
const downloads = (assets, version = "0.1.0") => ({
  version,
  tag: `v${version}`,
  date: "2026-12-20",
  assets,
});
const zip = {
  os: "windows",
  arch: "x64",
  kind: "zip",
  name: "EmuFleet_0.1.0_x64-portable.zip",
  size: 1,
  sha256: SHA,
  url: "https://github.com/loruorg/emufleet/releases/download/v0.1.0/EmuFleet_0.1.0_x64-portable.zip",
};

test("the manifest installs the portable zip", () => {
  const manifest = JSON.parse(renderManifest(downloads([zip])));
  assert.equal(manifest.version, "0.1.0");
  assert.deepEqual(manifest.architecture["64bit"], {
    url: "https://github.com/loruorg/emufleet/releases/download/v0.1.0/EmuFleet_0.1.0_x64-portable.zip",
    hash: SHA,
  });
  assert.equal(manifest.extract_dir, "EmuFleet");
  assert.deepEqual(manifest.shortcuts, [["EmuFleet.exe", "EmuFleet"]]);
  assert.deepEqual(manifest.bin, ["emufleet-mcp.exe", ["emufleet-mcp.exe", "emufleet"]]);
  assert.deepEqual(manifest.checkver, {
    github: "https://github.com/loruorg/emufleet",
  });
  assert.equal(
    manifest.autoupdate.architecture["64bit"].url,
    "https://github.com/loruorg/emufleet/releases/download/v$version/EmuFleet_$version_x64-portable.zip",
  );
  assert.equal(manifest.autoupdate.hash.url, "$baseurl/SHA256SUMS.txt");
});

test("Scoop's four-space JSON with a final newline", () => {
  const text = renderManifest(downloads([zip]));
  assert.ok(text.startsWith('{\n    "version": "0.1.0",\n'));
  assert.ok(text.endsWith("}\n"));
});

test("a release without the zip writes nothing", () => {
  assert.throws(() => renderManifest(downloads([])), /no EmuFleet_0\.1\.0_x64-portable\.zip/);
  assert.throws(() => renderManifest(downloads([zip], "1.0")), /no release version/);
});
