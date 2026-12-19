import { execFileSync } from "node:child_process";
import {
  copyFile,
  mkdir,
  mkdtemp,
  readFile,
  rm,
  writeFile,
} from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

// React and every exported asset read the same geometry. No image dependency.
const root = fileURLToPath(new URL("../", import.meta.url));
const geometry = JSON.parse(
  await readFile(
    path.join(root, "src/components/icons/logo-geometry.json"),
    "utf8",
  ),
);
const brandDir = path.join(root, "public/brand");
const temporary = await mkdtemp(path.join(tmpdir(), "emufleet-brand-"));

function svg(body) {
  return `<svg xmlns="http://www.w3.org/2000/svg" width="512" height="512" viewBox="${geometry.viewBox}">\n  <title>EmuFleet</title>\n  ${body}\n</svg>\n`;
}

const mark = (fill) =>
  `<path fill-rule="evenodd" clip-rule="evenodd" d="${geometry.path}" fill="${fill}"/>`;
const logo = svg(mark("currentColor"));
const favicon = svg(
  `<style>:root{color:#171717}@media(prefers-color-scheme:dark){:root{color:#ededed}}</style>\n  ${mark("currentColor")}`,
);
// Desktop icons are the mark on a black plate. macOS gets Apple's grid: an
// 824-unit plate at 100 units in from each edge of 1024, with continuous
// (smoothed) corners, so the system shows it as it shows its own icons.
// Windows and Linux draw no plate margin of their own, so their plate fills
// the canvas but for a thin edge. The mark is 17/32 of the macOS canvas and
// keeps its size relative to the plate on the fuller one.
const PLATE = "#0b0b0b";
const MARK = "#f2f2f2";

/**
 * A rounded square with continuous corners: each corner is a short circular
 * arc between two cubic transitions, the smoothing Apple's icon shape uses.
 * `smoothing` 0 is a plain rounded square.
 */
function continuousSquare(x, y, size, radius, smoothing) {
  const rad = (deg) => (deg * Math.PI) / 180;
  const p = Math.min((1 + smoothing) * radius, size / 2);
  const arcMeasure = 90 * (1 - smoothing);
  const arc = Math.sin(rad(arcMeasure / 2)) * radius * Math.SQRT2;
  const alpha = (90 - arcMeasure) / 2;
  const p3p4 = radius * Math.tan(rad(alpha / 2));
  const beta = 45 * smoothing;
  const c = p3p4 * Math.cos(rad(beta));
  const d = c * Math.tan(rad(beta));
  const b = (p - arc - c - d) / 3;
  const a = 2 * b;
  const n = (value) => Number(value.toFixed(3));
  const s = size;
  return [
    `M ${n(x + s - p)} ${n(y)}`,
    `c ${n(a)} 0 ${n(a + b)} 0 ${n(a + b + c)} ${n(d)}`,
    `a ${n(radius)} ${n(radius)} 0 0 1 ${n(arc)} ${n(arc)}`,
    `c ${n(d)} ${n(c)} ${n(d)} ${n(b + c)} ${n(d)} ${n(a + b + c)}`,
    `L ${n(x + s)} ${n(y + s - p)}`,
    `c 0 ${n(a)} 0 ${n(a + b)} ${n(-d)} ${n(a + b + c)}`,
    `a ${n(radius)} ${n(radius)} 0 0 1 ${n(-arc)} ${n(arc)}`,
    `c ${n(-c)} ${n(d)} ${n(-(b + c))} ${n(d)} ${n(-(a + b + c))} ${n(d)}`,
    `L ${n(x + p)} ${n(y + s)}`,
    `c ${n(-a)} 0 ${n(-(a + b))} 0 ${n(-(a + b + c))} ${n(-d)}`,
    `a ${n(radius)} ${n(radius)} 0 0 1 ${n(-arc)} ${n(-arc)}`,
    `c ${n(-d)} ${n(-c)} ${n(-d)} ${n(-(b + c))} ${n(-d)} ${n(-(a + b + c))}`,
    `L ${n(x)} ${n(y + p)}`,
    `c 0 ${n(-a)} 0 ${n(-(a + b))} ${n(d)} ${n(-(a + b + c))}`,
    `a ${n(radius)} ${n(radius)} 0 0 1 ${n(arc)} ${n(-arc)}`,
    `c ${n(c)} ${n(-d)} ${n(b + c)} ${n(-d)} ${n(a + b + c)} ${n(-d)}`,
    "Z",
  ].join(" ");
}

/** The mark centred on a plate of `size` at `inset` from each edge. */
function appIcon(inset, radius, smoothing) {
  const size = 1024 - 2 * inset;
  const scale = (17 * size) / 824;
  const offset = (1024 - 32 * scale) / 2;
  return `<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
  <title>EmuFleet</title>
  <path d="${continuousSquare(inset, inset, size, radius, smoothing)}" fill="${PLATE}"/>
  <g transform="translate(${offset} ${offset}) scale(${scale})">${mark(MARK)}</g>
</svg>
`;
}

// Apple's template: plate 824 at 100, corner radius 185.4, smoothed.
const macIcon = appIcon(100, 185.4, 0.6);
// Windows and Linux: a 32-unit edge, the same corner share of the plate.
const fullIcon = appIcon(32, (185.4 * 960) / 824, 0);

/** Run `tauri icon` on an SVG and return the folder it wrote. */
async function tauriIcons(name, source) {
  const input = path.join(temporary, `${name}.svg`);
  await writeFile(input, source);
  const output = path.join(temporary, name);
  execFileSync(
    process.execPath,
    [
      path.join(root, "node_modules/@tauri-apps/cli/tauri.js"),
      "icon",
      input,
      "--output",
      output,
    ],
    { cwd: root, stdio: "pipe" },
  );
  return output;
}

try {
  await mkdir(brandDir, { recursive: true });
  await writeFile(path.join(brandDir, "emufleet.svg"), logo);
  await writeFile(path.join(brandDir, "emufleet-app.svg"), macIcon);
  await writeFile(path.join(root, "public/favicon.svg"), favicon);
  const mac = await tauriIcons("mac", macIcon);
  const full = await tauriIcons("full", fullIcon);

  // Only desktop targets ship here. Do not add the CLI's mobile output.
  const icons = [
    [mac, "icon.icns"],
    ...[
      "32x32.png",
      "64x64.png",
      "128x128.png",
      "128x128@2x.png",
      "icon.png",
      "icon.ico",
      "Square30x30Logo.png",
      "Square44x44Logo.png",
      "Square71x71Logo.png",
      "Square89x89Logo.png",
      "Square107x107Logo.png",
      "Square142x142Logo.png",
      "Square150x150Logo.png",
      "Square284x284Logo.png",
      "Square310x310Logo.png",
      "StoreLogo.png",
    ].map((name) => [full, name]),
  ];
  for (const [folder, name] of icons) {
    await copyFile(
      path.join(folder, name),
      path.join(root, "src-tauri/icons", name),
    );
  }
  await copyFile(
    path.join(full, "icon.ico"),
    path.join(root, "public/favicon.ico"),
  );
  console.log(
    `Generated ${icons.length} desktop icons, the SVG logo, and both favicons.`,
  );
} finally {
  await rm(temporary, { recursive: true, force: true });
}
