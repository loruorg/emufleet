import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";

import { buildManifest, checksums, classify } from "./release-manifest.mjs";

const TAG = "v0.1.0";
const REPO = "loruorg/emufleet";
const PUBLISHED = "2026-12-20T10:30:00Z";

// What the four build jobs upload for 0.1.0.
const PACKAGES = [
  "EmuFleet_0.1.0_aarch64.dmg",
  "EmuFleet_0.1.0_x64.dmg",
  "EmuFleet_0.1.0_aarch64.app.tar.gz",
  "EmuFleet_0.1.0_x64.app.tar.gz",
  "EmuFleet_0.1.0_x64-setup.exe",
  "EmuFleet_0.1.0_x64_en-US.msi",
  "EmuFleet_0.1.0_x64-portable.zip",
  "EmuFleet_0.1.0_amd64.AppImage",
  "EmuFleet_0.1.0_amd64.deb",
  "EmuFleet-0.1.0-1.x86_64.rpm",
];
const SIGNED = [
  "EmuFleet_0.1.0_aarch64.app.tar.gz",
  "EmuFleet_0.1.0_x64.app.tar.gz",
  "EmuFleet_0.1.0_x64-setup.exe",
  "EmuFleet_0.1.0_x64_en-US.msi",
  "EmuFleet_0.1.0_amd64.AppImage",
  "EmuFleet_0.1.0_amd64.deb",
  "EmuFleet-0.1.0-1.x86_64.rpm",
];

function release(skip = []) {
  const dir = mkdtempSync(path.join(tmpdir(), "release-manifest-"));
  for (const name of PACKAGES) {
    if (!skip.includes(name)) writeFileSync(path.join(dir, name), `bytes of ${name}`);
  }
  for (const name of SIGNED) {
    if (!skip.includes(`${name}.sig`)) {
      writeFileSync(path.join(dir, `${name}.sig`), `signature of ${name}\n`);
    }
  }
  writeFileSync(path.join(dir, "EmuFleet_0.1.0_amd64.AppImage.zsync"), "zsync");
  return dir;
}

test("asset names map to os, arch and kind", () => {
  assert.deepEqual(classify("EmuFleet_0.1.0_aarch64.dmg"), { os: "macos", arch: "arm64", kind: "dmg" });
  assert.deepEqual(classify("EmuFleet_0.1.0_x64.dmg"), { os: "macos", arch: "x64", kind: "dmg" });
  assert.deepEqual(classify("EmuFleet_0.1.0_x64-setup.exe"), { os: "windows", arch: "x64", kind: "setup" });
  assert.deepEqual(classify("EmuFleet_0.1.0_x64_en-US.msi"), { os: "windows", arch: "x64", kind: "msi" });
  assert.deepEqual(classify("EmuFleet_0.1.0_x64-portable.zip"), { os: "windows", arch: "x64", kind: "zip" });
  assert.deepEqual(classify("EmuFleet_0.1.0_amd64.AppImage"), { os: "linux", arch: "x64", kind: "appimage" });
  assert.deepEqual(classify("EmuFleet_0.1.0_amd64.deb"), { os: "linux", arch: "x64", kind: "deb" });
  assert.deepEqual(classify("EmuFleet-0.1.0-1.x86_64.rpm"), { os: "linux", arch: "x64", kind: "rpm" });
  for (const other of [
    "EmuFleet_0.1.0_amd64.AppImage.sig",
    "EmuFleet_0.1.0_amd64.AppImage.zsync",
    "SHA256SUMS.txt",
    "latest.json",
    "downloads.json",
  ]) {
    assert.equal(classify(other), null, other);
  }
});

test("downloads.json follows the website contract", (t) => {
  const dir = release();
  t.after(() => rmSync(dir, { recursive: true }));
  const { downloads } = buildManifest({ dir, tag: TAG, repo: REPO, publishedAt: PUBLISHED });
  assert.equal(downloads.version, "0.1.0");
  assert.equal(downloads.tag, "v0.1.0");
  assert.equal(downloads.date, "2026-12-20");
  assert.deepEqual(
    downloads.assets.map((a) => `${a.os}/${a.arch}/${a.kind}`),
    [
      "macos/arm64/dmg",
      "macos/x64/dmg",
      "windows/x64/setup",
      "windows/x64/msi",
      "windows/x64/zip",
      "linux/x64/appimage",
      "linux/x64/deb",
      "linux/x64/rpm",
    ],
  );
  const dmg = downloads.assets[0];
  const bytes = "bytes of EmuFleet_0.1.0_aarch64.dmg";
  assert.deepEqual(Object.keys(dmg), ["os", "arch", "kind", "name", "size", "sha256", "url"]);
  assert.equal(dmg.name, "EmuFleet_0.1.0_aarch64.dmg");
  assert.equal(dmg.size, bytes.length);
  assert.equal(dmg.sha256, createHash("sha256").update(bytes).digest("hex"));
  assert.equal(
    dmg.url,
    "https://github.com/loruorg/emufleet/releases/download/v0.1.0/EmuFleet_0.1.0_aarch64.dmg",
  );
});

test("latest.json lists every updater platform with its signature", (t) => {
  const dir = release();
  t.after(() => rmSync(dir, { recursive: true }));
  const { latest } = buildManifest({
    dir,
    tag: TAG,
    repo: REPO,
    publishedAt: PUBLISHED,
    notes: "Fixes.",
  });
  assert.equal(latest.version, "0.1.0");
  assert.equal(latest.notes, "Fixes.");
  assert.equal(latest.pub_date, PUBLISHED);
  assert.deepEqual(Object.keys(latest.platforms).sort(), [
    "darwin-aarch64",
    "darwin-aarch64-app",
    "darwin-x86_64",
    "darwin-x86_64-app",
    "linux-x86_64",
    "linux-x86_64-appimage",
    "linux-x86_64-deb",
    "linux-x86_64-rpm",
    "windows-x86_64",
    "windows-x86_64-msi",
    "windows-x86_64-nsis",
  ]);
  assert.deepEqual(latest.platforms["darwin-aarch64"], {
    signature: "signature of EmuFleet_0.1.0_aarch64.app.tar.gz",
    url: "https://github.com/loruorg/emufleet/releases/download/v0.1.0/EmuFleet_0.1.0_aarch64.app.tar.gz",
  });
  assert.match(latest.platforms["windows-x86_64"].url, /x64-setup\.exe$/);
  assert.match(latest.platforms["linux-x86_64-rpm"].url, /x86_64\.rpm$/);
});

test("a missing package or signature stops the release", (t) => {
  const cases = [
    ["EmuFleet_0.1.0_x64.dmg", "macos-x64-dmg"],
    ["EmuFleet_0.1.0_amd64.deb.sig", "EmuFleet_0.1.0_amd64.deb.sig"],
  ];
  for (const [skip, reported] of cases) {
    const dir = release([skip]);
    t.after(() => rmSync(dir, { recursive: true }));
    assert.throws(
      () => buildManifest({ dir, tag: TAG, repo: REPO, publishedAt: PUBLISHED }),
      (error) => error.message === `Missing release assets: ${reported}`,
    );
  }
});

test("a doubled package stops the release", (t) => {
  const dir = release();
  t.after(() => rmSync(dir, { recursive: true }));
  writeFileSync(path.join(dir, "EmuFleet_0.1.0_x64_de-DE.msi"), "second msi");
  assert.throws(
    () => buildManifest({ dir, tag: TAG, repo: REPO, publishedAt: PUBLISHED }),
    /Two assets are windows-x64-msi/,
  );
});

test("the sums cover every file but themselves", (t) => {
  const dir = release();
  t.after(() => rmSync(dir, { recursive: true }));
  writeFileSync(path.join(dir, "SHA256SUMS.txt"), "old");
  const lines = checksums(dir).trimEnd().split("\n");
  assert.equal(lines.length, PACKAGES.length + SIGNED.length + 1);
  assert.ok(lines.every((line) => /^[0-9a-f]{64} {2}\S+$/.test(line)));
  assert.ok(!lines.some((line) => line.endsWith("SHA256SUMS.txt")));
});
