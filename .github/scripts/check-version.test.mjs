import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

import { mismatches, versionsOf } from "./check-version.mjs";

const files = (version) => ({
  packageJson: JSON.stringify({ name: "emufleet", version }),
  cargoToml: `[package]\nname = "emufleet"\nversion = "${version}"\nedition = "2024"\n\n[dependencies]\nserde = { version = "1" }\n`,
  cargoLock: `[[package]]\nname = "emu"\nversion = "9.9.9"\n\n[[package]]\nname = "emufleet"\nversion = "${version}"\n`,
  tauriConf: JSON.stringify({ productName: "EmuFleet", version }),
});

test("every manifest's version is read", () => {
  assert.deepEqual(versionsOf(files("1.2.3")), {
    "package.json": "1.2.3",
    "src-tauri/Cargo.toml": "1.2.3",
    "src-tauri/Cargo.lock": "1.2.3",
    "src-tauri/tauri.conf.json": "1.2.3",
  });
});

test("a matching tag passes and a stale manifest is named", () => {
  assert.deepEqual(mismatches("v1.2.3", versionsOf(files("1.2.3"))), []);
  const stale = { ...versionsOf(files("1.2.3")), "src-tauri/tauri.conf.json": "1.2.2" };
  assert.deepEqual(mismatches("v1.2.3", stale), [
    "src-tauri/tauri.conf.json says 1.2.2, the tag says 1.2.3.",
  ]);
});

test("a tag that is not a version fails", () => {
  assert.deepEqual(mismatches("v1.2", versionsOf(files("1.2"))), [
    "The tag v1.2 is not v<major>.<minor>.<patch>.",
  ]);
});

test("the repository's own manifests agree", () => {
  const root = new URL("../../", import.meta.url);
  const read = (file) => readFileSync(new URL(file, root), "utf8");
  const versions = versionsOf({
    packageJson: read("package.json"),
    cargoToml: read("src-tauri/Cargo.toml"),
    cargoLock: read("src-tauri/Cargo.lock"),
    tauriConf: read("src-tauri/tauri.conf.json"),
  });
  assert.equal(new Set(Object.values(versions)).size, 1, JSON.stringify(versions));
});
