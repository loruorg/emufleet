// Writes Casks/emufleet.rb from downloads.json of the latest EmuFleet release.
//
//   node .github/scripts/update-cask.mjs [downloads.json URL or file]
//
// Standard library only. Exits 0 when the cask already matches.

import { readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

export const DOWNLOADS =
  "https://github.com/loruorg/emufleet/releases/latest/download/downloads.json";
const CASK = new URL("../../Casks/emufleet.rb", import.meta.url);

// Every place EmuFleet and its web view keep data, caches and preferences:
// the app's own folders (named after the app) and the system's (named after
// the bundle identifier).
const ZAP = [
  "~/Library/Application Support/com.emufleet.desktop",
  "~/Library/Application Support/emufleet",
  "~/Library/Caches/com.emufleet.desktop",
  "~/Library/Caches/emufleet",
  "~/Library/HTTPStorages/com.emufleet.desktop",
  "~/Library/Logs/com.emufleet.desktop",
  "~/Library/Preferences/com.emufleet.desktop.plist",
  "~/Library/Saved Application State/com.emufleet.desktop.savedState",
  "~/Library/WebKit/com.emufleet.desktop",
];

/** The cask for a downloads.json. Throws when a DMG is missing. Pure. */
export function renderCask(downloads) {
  const { version } = downloads;
  if (!/^\d+\.\d+\.\d+$/.test(version ?? "")) {
    throw new Error(`downloads.json has no release version: ${version}`);
  }
  const dmg = (arch, file) => {
    const asset = downloads.assets.find(
      (a) => a.os === "macos" && a.arch === arch && a.kind === "dmg",
    );
    const name = `EmuFleet_${version}_${file}.dmg`;
    if (!asset || asset.name !== name || !/^[0-9a-f]{64}$/.test(asset.sha256)) {
      throw new Error(`downloads.json has no ${name} with a SHA-256`);
    }
    return asset.sha256;
  };
  const arm = dmg("arm64", "aarch64");
  const intel = dmg("x64", "x64");
  return `cask "emufleet" do
  arch arm: "aarch64", intel: "x64"

  version "${version}"
  sha256 arm:   "${arm}",
         intel: "${intel}"

  url "https://github.com/loruorg/emufleet/releases/download/v#{version}/EmuFleet_#{version}_#{arch}.dmg"
  name "EmuFleet"
  desc "Runs Android apps in windows of their own"
  homepage "https://emufleet.com/"

  livecheck do
    url :url
    strategy :github_latest
  end

  auto_updates true
  depends_on macos: ">= :monterey"

  app "EmuFleet.app"
  binary "#{appdir}/EmuFleet.app/Contents/MacOS/emufleet-mcp"
  binary "#{appdir}/EmuFleet.app/Contents/MacOS/emufleet-mcp", target: "emufleet"

  zap trash: [
${ZAP.map((path) => `    "${path}",`).join("\n")}
  ]
end
`;
}

async function load(source) {
  if (/^https:\/\//.test(source)) {
    const response = await fetch(source, { redirect: "follow" });
    if (!response.ok) throw new Error(`${source}: HTTP ${response.status}`);
    return response.json();
  }
  return JSON.parse(await readFile(source, "utf8"));
}

async function main() {
  const downloads = await load(process.argv[2] ?? DOWNLOADS);
  const cask = renderCask(downloads);
  const current = await readFile(CASK, "utf8").catch(() => "");
  if (current === cask) {
    console.log(`Casks/emufleet.rb is current at ${downloads.version}.`);
    return;
  }
  await writeFile(CASK, cask);
  console.log(`Casks/emufleet.rb now names ${downloads.version}.`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(error.message);
    process.exit(1);
  });
}
