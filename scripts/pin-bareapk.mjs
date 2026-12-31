#!/usr/bin/env node
/**
 * Pin a release of BareAPK, the program that runs the Android apps.
 *
 *   node scripts/pin-bareapk.mjs 0.1.2
 *
 * Writes the version, the SHA-256 and the size of its six files into
 * `src-tauri/src/compat/program.json`. The checksums of the release's
 * `SHA256SUMS` and those that GitHub made of the files must agree.
 */

import { readFile, writeFile } from "node:fs/promises";

const REPO = "loruorg/bareapk";
const PINS = new URL("../src-tauri/src/compat/program.json", import.meta.url);
const TARGETS = [
  "aarch64-apple-darwin",
  "x86_64-apple-darwin",
  "aarch64-pc-windows-msvc",
  "x86_64-pc-windows-msvc",
  "aarch64-unknown-linux-gnu",
  "x86_64-unknown-linux-gnu",
];

async function get(url) {
  const answer = await fetch(url, { headers: { "User-Agent": "emufleet" } });
  if (!answer.ok) throw new Error(`${url} answered ${answer.status}`);
  return answer;
}

const version = process.argv[2];
if (!/^\d+\.\d+\.\d+$/.test(version ?? "")) {
  console.error("usage: node scripts/pin-bareapk.mjs <version>");
  process.exit(2);
}

const release = await (
  await get(`https://api.github.com/repos/${REPO}/releases/tags/v${version}`)
).json();
const assets = new Map(release.assets.map((asset) => [asset.name, asset]));
const sums = new Map(
  (
    await (
      await get(
        `https://github.com/${REPO}/releases/download/v${version}/SHA256SUMS`,
      )
    ).text()
  )
    .split("\n")
    .filter(Boolean)
    .map((line) => line.split(/\s+\*?/, 2).reverse()),
);

const files = {};
for (const target of TARGETS) {
  const ending = target.includes("windows") ? "zip" : "tar.gz";
  const name = `bareapk-${version}-${target}.${ending}`;
  const asset = assets.get(name);
  const sha256 = sums.get(name);
  if (!asset || !sha256) throw new Error(`The release has no ${name}`);
  if (asset.digest !== `sha256:${sha256}`)
    throw new Error(`${name}: SHA256SUMS and GitHub do not agree`);
  files[target] = { sha256, size: asset.size };
}

const pins = JSON.parse(await readFile(PINS, "utf8"));
await writeFile(
  PINS,
  `${JSON.stringify({ ...pins, version, files }, null, 2)}\n`,
);
console.log(`BareAPK ${version} is pinned.`);
