// Fails unless the tag names the version every manifest carries:
// package.json, src-tauri/Cargo.toml, src-tauri/Cargo.lock and
// src-tauri/tauri.conf.json. Prints the version.
//
//   node .github/scripts/check-version.mjs <tag> [repo-root]

import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

/** The app version each manifest names, read from file contents. Pure. */
export function versionsOf({ packageJson, cargoToml, cargoLock, tauriConf }) {
  const cargoPackage = /^\[package\]\s*\n(?:[^[].*\n)*?version\s*=\s*"([^"]+)"/m.exec(cargoToml);
  const lockEntry = /\[\[package\]\]\s*\nname = "emufleet"\s*\nversion = "([^"]+)"/.exec(cargoLock);
  return {
    "package.json": JSON.parse(packageJson).version ?? null,
    "src-tauri/Cargo.toml": cargoPackage?.[1] ?? null,
    "src-tauri/Cargo.lock": lockEntry?.[1] ?? null,
    "src-tauri/tauri.conf.json": JSON.parse(tauriConf).version ?? null,
  };
}

/** The mismatches between the tag and the manifests, one line each. Pure. */
export function mismatches(tag, versions) {
  const match = /^v(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)$/.exec(tag);
  if (!match) return [`The tag ${tag} is not v<major>.<minor>.<patch>.`];
  return Object.entries(versions)
    .filter(([, version]) => version !== match[1])
    .map(([file, version]) => `${file} says ${version ?? "nothing"}, the tag says ${match[1]}.`);
}

function main() {
  const [tag, root = "."] = process.argv.slice(2);
  if (!tag) {
    console.error("usage: check-version.mjs <tag> [repo-root]");
    process.exit(2);
  }
  const read = (file) => readFileSync(path.join(root, file), "utf8");
  const versions = versionsOf({
    packageJson: read("package.json"),
    cargoToml: read("src-tauri/Cargo.toml"),
    cargoLock: read("src-tauri/Cargo.lock"),
    tauriConf: read("src-tauri/tauri.conf.json"),
  });
  const problems = mismatches(tag, versions);
  if (problems.length > 0) {
    for (const problem of problems) console.error(`::error::${problem}`);
    process.exit(1);
  }
  console.log(tag.slice(1));
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main();
