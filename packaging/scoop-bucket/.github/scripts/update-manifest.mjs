// Writes bucket/emufleet.json from downloads.json of the latest EmuFleet
// release.
//
//   node .github/scripts/update-manifest.mjs [downloads.json URL or file]
//
// Standard library only. Exits 0 when the manifest already matches.

import { readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

export const DOWNLOADS =
  "https://github.com/loruorg/emufleet/releases/latest/download/downloads.json";
const MANIFEST = new URL("../../bucket/emufleet.json", import.meta.url);
const RELEASES = "https://github.com/loruorg/emufleet/releases/download";

/** The manifest for a downloads.json. Throws when the zip is missing. Pure. */
export function renderManifest(downloads) {
  const { version } = downloads;
  if (!/^\d+\.\d+\.\d+$/.test(version ?? "")) {
    throw new Error(`downloads.json has no release version: ${version}`);
  }
  const name = `EmuFleet_${version}_x64-portable.zip`;
  const zip = downloads.assets.find(
    (a) => a.os === "windows" && a.arch === "x64" && a.kind === "zip",
  );
  if (!zip || zip.name !== name || !/^[0-9a-f]{64}$/.test(zip.sha256)) {
    throw new Error(`downloads.json has no ${name} with a SHA-256`);
  }
  const manifest = {
    version,
    description: "Android apps in windows of their own",
    homepage: "https://emufleet.com/",
    license: "MIT",
    notes: "This copy does not update itself. Run 'scoop update emufleet'.",
    architecture: {
      "64bit": {
        url: `${RELEASES}/v${version}/${name}`,
        hash: zip.sha256,
      },
    },
    extract_dir: "EmuFleet",
    bin: ["emufleet-mcp.exe", ["emufleet-mcp.exe", "emufleet"]],
    shortcuts: [["EmuFleet.exe", "EmuFleet"]],
    checkver: {
      github: "https://github.com/loruorg/emufleet",
    },
    autoupdate: {
      architecture: {
        "64bit": {
          url: `${RELEASES}/v$version/EmuFleet_$version_x64-portable.zip`,
        },
      },
      hash: {
        url: "$baseurl/SHA256SUMS.txt",
      },
    },
  };
  return `${JSON.stringify(manifest, null, 4)}\n`;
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
  const manifest = renderManifest(downloads);
  const current = await readFile(MANIFEST, "utf8").catch(() => "");
  if (current === manifest) {
    console.log(`bucket/emufleet.json is current at ${downloads.version}.`);
    return;
  }
  await writeFile(MANIFEST, manifest);
  console.log(`bucket/emufleet.json now names ${downloads.version}.`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(error.message);
    process.exit(1);
  });
}
