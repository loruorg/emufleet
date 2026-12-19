// Writes the release's index files from the assets the build jobs uploaded:
//
//   latest.json      the in-app updater feed (Tauri's static JSON format)
//   downloads.json   what the website and the Homebrew and Scoop repos read
//   SHA256SUMS.txt   every asset, these two JSON files included
//
//   node .github/scripts/release-manifest.mjs <assets-dir> <tag> <repo> <published-at> [notes-file]
//
// <published-at> is an RFC 3339 UTC time; downloads.json keeps its day. A
// missing or doubled asset fails the run before anything is written, so a
// release never goes out half indexed.

import { createHash } from "node:crypto";
import { readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

/** Every download a release must have: [os, arch, kind]. */
export const REQUIRED_DOWNLOADS = [
  ["macos", "arm64", "dmg"],
  ["macos", "x64", "dmg"],
  ["windows", "x64", "setup"],
  ["windows", "x64", "msi"],
  ["windows", "x64", "zip"],
  ["linux", "x64", "appimage"],
  ["linux", "x64", "deb"],
  ["linux", "x64", "rpm"],
];

/** Updater feed keys and the package each one installs. */
export const UPDATER_PLATFORMS = {
  "darwin-aarch64": "macos-arm64-app",
  "darwin-aarch64-app": "macos-arm64-app",
  "darwin-x86_64": "macos-x64-app",
  "darwin-x86_64-app": "macos-x64-app",
  "windows-x86_64": "windows-x64-setup",
  "windows-x86_64-nsis": "windows-x64-setup",
  "windows-x86_64-msi": "windows-x64-msi",
  "linux-x86_64": "linux-x64-appimage",
  "linux-x86_64-appimage": "linux-x64-appimage",
  "linux-x86_64-deb": "linux-x64-deb",
  "linux-x86_64-rpm": "linux-x64-rpm",
};

const ARCH = { aarch64: "arm64", arm64: "arm64", x64: "x64", x86_64: "x64", amd64: "x64" };

/**
 * What an asset is, from its file name: { os, arch, kind }, or null for a
 * file that is not a package (signatures, .zsync, the index files).
 */
export function classify(name) {
  const rules = [
    [/_(aarch64|x64)\.app\.tar\.gz$/, "macos", "app"],
    [/_(aarch64|x64)\.dmg$/, "macos", "dmg"],
    [/_(x64|arm64)-setup\.exe$/, "windows", "setup"],
    [/_(x64|arm64)_[A-Za-z-]+\.msi$/, "windows", "msi"],
    [/_(x64|arm64)-portable\.zip$/, "windows", "zip"],
    [/_(amd64|aarch64)\.AppImage$/, "linux", "appimage"],
    [/_(amd64|arm64)\.deb$/, "linux", "deb"],
    [/\.(x86_64|aarch64)\.rpm$/, "linux", "rpm"],
    [/_(amd64|aarch64|x86_64)\.flatpak$/, "linux", "flatpak"],
  ];
  for (const [pattern, os, kind] of rules) {
    const match = pattern.exec(name);
    if (match) return { os, arch: ARCH[match[1]], kind };
  }
  return null;
}

const sha256 = (file) =>
  createHash("sha256").update(readFileSync(file)).digest("hex");

/** Index the assets in `dir`. Pure apart from reading the files. */
export function buildManifest({ dir, tag, repo, publishedAt, notes = "" }) {
  const version = tag.replace(/^v/, "");
  const date = publishedAt.slice(0, 10);
  const url = (name) =>
    `https://github.com/${repo}/releases/download/${tag}/${encodeURIComponent(name)}`;
  const names = readdirSync(dir).filter((name) => statSync(path.join(dir, name)).isFile());

  const packages = new Map();
  for (const name of names) {
    const kind = classify(name);
    if (!kind) continue;
    const key = `${kind.os}-${kind.arch}-${kind.kind}`;
    if (packages.has(key)) {
      throw new Error(`Two assets are ${key}: ${packages.get(key).name} and ${name}`);
    }
    packages.set(key, { ...kind, name });
  }

  const missing = REQUIRED_DOWNLOADS.map((parts) => parts.join("-")).filter(
    (key) => !packages.has(key),
  );
  for (const key of new Set(Object.values(UPDATER_PLATFORMS))) {
    if (!packages.has(key)) missing.push(key);
    else if (!names.includes(`${packages.get(key).name}.sig`)) {
      missing.push(`${packages.get(key).name}.sig`);
    }
  }
  if (missing.length > 0) {
    throw new Error(`Missing release assets: ${[...new Set(missing)].join(", ")}`);
  }

  const platforms = {};
  for (const [platform, key] of Object.entries(UPDATER_PLATFORMS)) {
    const { name } = packages.get(key);
    platforms[platform] = {
      signature: readFileSync(path.join(dir, `${name}.sig`), "utf8").trim(),
      url: url(name),
    };
  }
  const latest = {
    version,
    notes,
    pub_date: publishedAt,
    platforms,
  };

  const order = (asset) =>
    REQUIRED_DOWNLOADS.findIndex(
      ([os, arch, kind]) => os === asset.os && arch === asset.arch && kind === asset.kind,
    );
  const assets = [...packages.values()]
    .filter((asset) => asset.kind !== "app")
    .sort((a, b) => order(a) - order(b) || a.name.localeCompare(b.name))
    .map(({ os, arch, kind, name }) => ({
      os,
      arch,
      kind,
      name,
      size: statSync(path.join(dir, name)).size,
      sha256: sha256(path.join(dir, name)),
      url: url(name),
    }));
  const downloads = { version, tag, date, assets };

  return { latest, downloads };
}

/** `sha256sum` lines for every file in `dir`, sorted by name. */
export function checksums(dir) {
  return readdirSync(dir)
    .filter((name) => name !== "SHA256SUMS.txt" && statSync(path.join(dir, name)).isFile())
    .sort()
    .map((name) => `${sha256(path.join(dir, name))}  ${name}\n`)
    .join("");
}

function main() {
  const [dir, tag, repo, publishedAt, notesFile] = process.argv.slice(2);
  if (
    !dir ||
    !/^v\d+\.\d+\.\d+/.test(tag ?? "") ||
    !repo ||
    !/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?Z$/.test(publishedAt ?? "")
  ) {
    console.error(
      "usage: release-manifest.mjs <assets-dir> <vX.Y.Z> <owner/repo> <YYYY-MM-DDTHH:MM:SSZ> [notes-file]",
    );
    process.exit(2);
  }
  const notes = notesFile ? readFileSync(notesFile, "utf8").trim() : "";
  const { latest, downloads } = buildManifest({ dir, tag, repo, publishedAt, notes });
  writeFileSync(path.join(dir, "latest.json"), `${JSON.stringify(latest, null, 2)}\n`);
  writeFileSync(path.join(dir, "downloads.json"), `${JSON.stringify(downloads, null, 2)}\n`);
  writeFileSync(path.join(dir, "SHA256SUMS.txt"), checksums(dir));
  console.log(`Indexed ${downloads.assets.length} downloads and ${Object.keys(latest.platforms).length} updater platforms.`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main();
