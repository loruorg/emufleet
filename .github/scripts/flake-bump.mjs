// Points flake.nix at a release's AppImage: its version and its hash.
//
//   node .github/scripts/flake-bump.mjs <flake.nix> <version> <sha256 hex>
//
// The release workflow runs it after publishing.

import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

/** The SRI form Nix writes, `sha256-<base64>`, of a hex SHA-256. Pure. */
export function sri(hex) {
  if (!/^[0-9a-f]{64}$/.test(hex)) throw new Error(`Not a SHA-256: ${hex}`);
  return `sha256-${Buffer.from(hex, "hex").toString("base64")}`;
}

/** flake.nix with the release line replaced. Pure. Throws without one. */
export function bump(flake, version, hex) {
  if (!/^\d+\.\d+\.\d+$/.test(version)) throw new Error(`Not a version: ${version}`);
  const pattern = /^(\s*)release = \{ version = "[^"]*"; hash = "[^"]*"; \};$/m;
  if (!pattern.test(flake)) throw new Error("flake.nix has no release line");
  return flake.replace(
    pattern,
    `$1release = { version = "${version}"; hash = "${sri(hex)}"; };`,
  );
}

function main() {
  const [file, version, hex] = process.argv.slice(2);
  if (!file || !version || !hex) {
    console.error("usage: flake-bump.mjs <flake.nix> <version> <sha256 hex>");
    process.exit(2);
  }
  writeFileSync(file, bump(readFileSync(file, "utf8"), version, hex));
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main();
