import assert from "node:assert/strict";
import test from "node:test";

import { parseSubject, renderChanges, renderNotes } from "./release-notes.mjs";

test("conventional subjects parse, others do not", () => {
  assert.deepEqual(parseSubject("feat: device groups"), { type: "feat", text: "device groups" });
  assert.deepEqual(parseSubject("fix(api)!: token check"), { type: "fix", text: "api: token check" });
  assert.equal(parseSubject("Merge branch main"), null);
});

test("changes list features, fixes and performance only", () => {
  const changes = renderChanges(
    [
      "feat: device groups",
      "fix: quit keeps devices",
      "perf: faster frames",
      "chore(deps): bump tokio",
      "ci: pin actions",
      "docs: releasing",
    ],
    false,
  );
  assert.equal(
    changes,
    [
      "### Features",
      "",
      "- device groups",
      "",
      "### Fixes",
      "",
      "- quit keeps devices",
      "",
      "### Performance",
      "",
      "- faster frames",
    ].join("\n"),
  );
});

test("the first release and a maintenance release say so", () => {
  assert.equal(renderChanges([], true), "First release.");
  assert.equal(
    renderChanges(["chore: deps"], false),
    "Maintenance: dependency and build updates.",
  );
});

test("the notes link each download and name the install commands", () => {
  const asset = (os, arch, kind, name) => ({
    os,
    arch,
    kind,
    name,
    size: 1,
    sha256: "0".repeat(64),
    url: `https://github.com/loruorg/emufleet/releases/download/v0.1.0/${name}`,
  });
  const notes = renderNotes({
    changes: "First release.",
    repo: "loruorg/emufleet",
    downloads: {
      version: "0.1.0",
      tag: "v0.1.0",
      date: "2026-12-20",
      assets: [
        asset("macos", "arm64", "dmg", "EmuFleet_0.1.0_aarch64.dmg"),
        asset("linux", "x64", "deb", "EmuFleet_0.1.0_amd64.deb"),
        asset("linux", "x64", "rpm", "EmuFleet-0.1.0-1.x86_64.rpm"),
      ],
    },
  });
  assert.ok(notes.startsWith("First release.\n"));
  assert.match(
    notes,
    /\| macOS, Apple silicon \| \[EmuFleet_0\.1\.0_aarch64\.dmg\]\(https:\/\/github\.com\/loruorg\/emufleet\/releases\/download\/v0\.1\.0\/EmuFleet_0\.1\.0_aarch64\.dmg\) \|/,
  );
  assert.ok(!notes.includes("macOS, Intel"));
  assert.ok(notes.includes("brew install --cask loruorg/tap/emufleet"));
  assert.ok(notes.includes("scoop install loruorg/emufleet"));
  assert.ok(notes.includes("sudo apt install ./EmuFleet_0.1.0_amd64.deb"));
  assert.ok(notes.includes("sudo dnf install ./EmuFleet-0.1.0-1.x86_64.rpm"));
  assert.ok(notes.includes("nix run github:loruorg/emufleet"));
  assert.ok(notes.includes("gh attestation verify <file> --repo loruorg/emufleet"));
});
