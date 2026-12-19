// Writes the release notes from the conventional commit subjects since the
// previous tag, with the downloads and the install commands. When
// .github/notes/<tag>.md exists, its text is the list of changes instead.
//
//   node .github/scripts/release-notes.mjs <tag> <changes.md> [<downloads.json> <notes.md>]
//
// changes.md is only the list of changes, for the updater feed. With
// downloads.json, notes.md gets the release body. Runs in a full clone
// (fetch-depth 0), so the tags are there.

import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const SECTIONS = [
  ["feat", "Features"],
  ["fix", "Fixes"],
  ["perf", "Performance"],
];

const LABELS = {
  "macos-arm64-dmg": "macOS, Apple silicon",
  "macos-x64-dmg": "macOS, Intel",
  "windows-x64-setup": "Windows, installer",
  "windows-x64-msi": "Windows, MSI",
  "windows-x64-zip": "Windows, portable",
  "linux-x64-appimage": "Linux, AppImage",
  "linux-x64-deb": "Linux, .deb (Debian, Ubuntu)",
  "linux-x64-rpm": "Linux, .rpm (Fedora, openSUSE)",
  "linux-x64-flatpak": "Linux, Flatpak",
};

/** `type(scope)!: text` -> { type, text }, or null for another subject. */
export function parseSubject(subject) {
  const match = /^([a-z]+)(\([^)]*\))?!?: (.+)$/.exec(subject.trim());
  return match ? { type: match[1], text: match[2] ? `${match[2].slice(1, -1)}: ${match[3]}` : match[3] } : null;
}

/** The list of user-facing changes, as Markdown. */
export function renderChanges(subjects, firstRelease) {
  if (firstRelease) return "First release.";
  const parsed = subjects.map(parseSubject).filter(Boolean);
  const parts = [];
  for (const [type, title] of SECTIONS) {
    const items = parsed.filter((p) => p.type === type).map((p) => `- ${p.text}`);
    if (items.length > 0) parts.push(`### ${title}\n\n${items.join("\n")}`);
  }
  return parts.length > 0 ? parts.join("\n\n") : "Maintenance: dependency and build updates.";
}

/** The release body: changes, downloads, install commands, verification. */
export function renderNotes({ changes, downloads, repo }) {
  const byKey = new Map(downloads.assets.map((a) => [`${a.os}-${a.arch}-${a.kind}`, a]));
  const rows = Object.entries(LABELS)
    .filter(([key]) => byKey.has(key))
    .map(([key, label]) => {
      const asset = byKey.get(key);
      return `| ${label} | [${asset.name}](${asset.url}) |`;
    });
  const deb = byKey.get("linux-x64-deb")?.name;
  const rpm = byKey.get("linux-x64-rpm")?.name;
  return `${changes}

## Download

| System | File |
| --- | --- |
${rows.join("\n")}

## Install

macOS, with Homebrew:

\`\`\`sh
brew tap loruorg/tap
brew trust loruorg/tap
brew install --cask loruorg/tap/emufleet
\`\`\`

Windows, with Scoop:

\`\`\`sh
scoop bucket add loruorg https://github.com/loruorg/scoop-bucket
scoop install loruorg/emufleet
\`\`\`

Debian and Ubuntu, from the downloaded file:

\`\`\`sh
sudo apt install ./${deb}
\`\`\`

Fedora and openSUSE, from the downloaded file:

\`\`\`sh
sudo dnf install ./${rpm}
\`\`\`

Nix:

\`\`\`sh
nix run github:${repo}
\`\`\`

## Verify

\`SHA256SUMS.txt\` lists every file of this release. Each file also has a build provenance attestation:

\`\`\`sh
sha256sum --check --ignore-missing SHA256SUMS.txt
gh attestation verify <file> --repo ${repo}
\`\`\`
`;
}

/** The hand-written changes of `tag`, or null when there are none. */
export function notesFileFor(tag) {
  const file = fileURLToPath(new URL(`../notes/${tag}.md`, import.meta.url));
  return existsSync(file) ? file : null;
}

function git(...args) {
  return execFileSync("git", args, { encoding: "utf8" }).trim();
}

/** The newest release tag before `tag`, or null for the first release. */
function previousTag(tag) {
  const tags = git("tag", "--list", "v[0-9]*", "--sort=-version:refname", "--merged", tag)
    .split("\n")
    .filter((t) => /^v\d+\.\d+\.\d+$/.test(t) && t !== tag);
  return tags[0] ?? null;
}

function main() {
  const [tag, changesFile, downloadsFile, notesFile] = process.argv.slice(2);
  if (!tag || !changesFile || Boolean(downloadsFile) !== Boolean(notesFile)) {
    console.error("usage: release-notes.mjs <tag> <changes.md> [<downloads.json> <notes.md>]");
    process.exit(2);
  }
  const previous = previousTag(tag);
  const subjects = previous
    ? git("log", "--no-merges", "--format=%s", `${previous}..${tag}`).split("\n").filter(Boolean)
    : [];
  const written = notesFileFor(tag);
  const changes = written
    ? readFileSync(written, "utf8").trim()
    : renderChanges(subjects, previous === null);
  writeFileSync(changesFile, `${changes}\n`);
  if (downloadsFile) {
    const downloads = JSON.parse(readFileSync(downloadsFile, "utf8"));
    const repo = process.env.GITHUB_REPOSITORY ?? "loruorg/emufleet";
    writeFileSync(notesFile, renderNotes({ changes, downloads, repo }));
  }
  console.log(`Notes for ${tag} since ${previous ?? "the first commit"}: ${subjects.length} commits.`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main();
