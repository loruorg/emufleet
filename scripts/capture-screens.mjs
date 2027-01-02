#!/usr/bin/env node
/**
 * Capture the app's screens from `next dev` with the dev harness (fixture
 * backend in `src/dev/`), in headless Chromium.
 *
 *   node scripts/capture-screens.mjs <out-dir> [--only a,b] [--theme dark|light] [--wait ms] [--size 430x433] [--url http://127.0.0.1:3000]
 *
 * Starts `next dev` on a free port, saves one PNG per scene and theme to
 * `<out-dir>`, then stops the server and the browser. The window is
 * 430 x 880 at 2x. `--size` gives it another one, for a small screen. With
 * `--url` it uses a server that runs already.
 */

import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdir, readdir } from "node:fs/promises";
import { createServer } from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { chromium } from "playwright-core";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

const MAIN = { width: 430, height: 880 };

/** How many scenes load at the same time. */
const PAGES = 4;

/** Open a phone from the Phones tab, then the rows with these names. */
const phone =
  (name, ...rows) =>
  async (page) => {
    await tab("Phones")(page);
    await page.locator(`[data-phone-id]:has-text("${name}")`).first().click();
    for (const row of rows) {
      await page.waitForTimeout(450);
      await page
        .locator(".stack-layer:last-child")
        .getByRole("button", { name: new RegExp(`^${row}`, "i") })
        .first()
        .click();
    }
  };

/** Press the map at a part of its width and height. */
const pressMap = async (page, x, y) => {
  const box = await page.getByRole("application").boundingBox();
  await page.mouse.click(box.x + box.width * x, box.y + box.height * y);
};

const SMALL = { width: 360, height: 640 };

/** Press a tab in the tab bar by its accessible name. */
const tab = (name) => async (page) => {
  await page
    .getByRole("navigation")
    .getByRole("button", { name: new RegExp(`^${name}`, "i") })
    .click();
};

/** Open the proxies or VPNs from Connect, and maybe one of them. */
const route = (list, name) => async (page) => {
  await tab("Connect")(page);
  await press(`^${list}`)(page);
  if (!name) return;
  await page.waitForTimeout(600);
  await press(`^${name}`)(page);
};

const press = (name) => async (page) => {
  await page.getByRole("button", { name: new RegExp(name, "i") }).click();
};

/** Drop files on the window, as the webview reports a drop. */
const drop =
  (...paths) =>
  async (page) => {
    await page.evaluate(
      (files) =>
        window.__TAURI_INTERNALS__.invoke("plugin:event|emit", {
          event: "tauri://drag-drop",
          payload: { paths: files, position: { x: 200, y: 400 } },
        }),
      paths,
    );
  };

/** The sheet of an app: a right click on its icon. */
const appSheet = (name) => async (page) => {
  await page.locator(`[data-app-id][aria-label^="${name}"]`).click({
    button: "right",
  });
  await page.waitForTimeout(500);
};

/** Open an app from its icon, and wait for what comes of it. */
const openApp = (name) => async (page) => {
  await page.locator(`[data-app-id][aria-label^="${name}"]`).click();
};

/**
 * The scenes. `query` picks the fixture state (see `src/dev/backend.ts`),
 * `act` drives the page, `wait` lets motion settle before the shot.
 */
const SCENES = [
  { name: "phones", query: "scene=apps", act: tab("Phones"), wait: 900 },
  {
    name: "phones-one",
    query: "phones=one",
    act: tab("Phones"),
    wait: 900,
  },
  {
    name: "phones-many",
    query: "phones=many",
    act: tab("Phones"),
    wait: 900,
  },
  {
    name: "phones-long",
    query: "phones=long&compat=long",
    viewport: SMALL,
    act: tab("Phones"),
    wait: 900,
  },
  {
    name: "phones-unread",
    query: "phones=unread",
    act: tab("Phones"),
    wait: 900,
  },
  {
    name: "phones-switch",
    query: "scene=apps",
    act: press("Change the phone$"),
    wait: 900,
  },
  {
    name: "phones-sheet",
    query: "scene=apps",
    act: async (page) => {
      await tab("Phones")(page);
      await page
        .locator('[data-phone-id="phone-2"]')
        .click({ button: "right" });
    },
    wait: 900,
  },
  {
    name: "phones-new",
    query: "scene=apps",
    act: async (page) => {
      await tab("Phones")(page);
      await page.getByRole("button", { name: "New phone" }).first().click();
    },
    wait: 900,
  },
  {
    name: "phones-new-search",
    query: "scene=apps",
    act: async (page) => {
      await tab("Phones")(page);
      await page.getByRole("button", { name: "New phone" }).first().click();
      await page.getByRole("textbox", { name: "Search models" }).fill("s24");
    },
    wait: 900,
  },
  {
    // Two presses: the model, and the phone is there with its empty home.
    name: "phones-made",
    query: "scene=apps",
    act: async (page) => {
      await tab("Phones")(page);
      await page.getByRole("button", { name: "New phone" }).first().click();
      await page.getByRole("button", { name: /^Xperia 1 V/ }).click();
      await page.getByText("From your other phones").waitFor();
    },
    wait: 900,
  },
  {
    name: "phones-bare",
    query: "phones=bare",
    viewport: SMALL,
    wait: 1200,
  },
  { name: "phone", query: "scene=apps", act: phone("Pixel 8"), wait: 900 },
  {
    name: "phone-full",
    query: "phones=full,mobile",
    act: async (page) => {
      await phone("Pixel 8")(page);
      await page.waitForTimeout(500);
      await page
        .getByRole("button", { name: /^Remove/ })
        .scrollIntoViewIfNeeded();
    },
    wait: 600,
  },
  {
    name: "phone-long",
    query: "phones=long&compat=long",
    viewport: SMALL,
    act: phone("The phone that"),
    wait: 900,
  },
  {
    name: "phone-place",
    query: "scene=apps",
    act: phone("Pixel 8", "Place"),
    wait: 1600,
  },
  {
    name: "phone-place-search",
    query: "scene=apps",
    act: async (page) => {
      await phone("Pixel 8", "Place")(page);
      await page.waitForTimeout(900);
      await page.getByRole("combobox", { name: /^City/ }).fill("san");
    },
    wait: 900,
  },
  {
    name: "phone-place-abroad",
    query: "scene=apps",
    act: async (page) => {
      await phone("Pixel 8", "Place")(page);
      await page.waitForTimeout(900);
      await page.getByRole("combobox", { name: /^City/ }).fill("kyoto");
      await page.waitForTimeout(300);
      await page.keyboard.press("Enter");
    },
    wait: 1800,
  },
  {
    name: "phone-place-way",
    query: "scene=apps",
    act: async (page) => {
      await phone("Pixel 8", "Place", "Move to another place")(page);
      await page.waitForTimeout(600);
      await pressMap(page, 0.75, 0.3);
    },
    wait: 2600,
  },
  {
    name: "phone-place-moving",
    query: "phones=moving",
    act: async (page) => {
      await phone("Pixel 8", "Place")(page);
      await page.waitForTimeout(900);
      await press("Show the whole way$")(page);
    },
    wait: 1600,
  },
  {
    name: "phone-battery",
    query: "scene=apps",
    act: phone("Pixel 8", "Battery"),
    wait: 900,
  },
  {
    name: "phone-internet",
    query: "scene=apps",
    act: phone("Pixel 8", "Internet"),
    wait: 900,
  },
  {
    name: "phone-internet-mobile",
    query: "phones=mobile,routed",
    act: phone("Pixel 8", "Internet"),
    wait: 900,
  },
  {
    name: "phone-region",
    query: "scene=apps",
    act: phone("Pixel 8", "Country and language"),
    wait: 900,
  },
  {
    name: "phone-country",
    query: "scene=apps",
    act: phone("Pixel 8", "Country and language", "Country"),
    wait: 900,
  },
  {
    name: "phone-zone",
    query: "scene=apps",
    act: phone("Tokyo", "Country and language", "Time zone"),
    wait: 900,
  },
  {
    name: "phone-files",
    query: "phones=full",
    act: phone("Pixel 8", "Photos and files"),
    wait: 900,
  },
  {
    name: "phone-file-edit",
    query: "phones=full",
    act: phone("Pixel 8", "Photos and files", "version"),
    wait: 900,
  },
  {
    name: "phone-camera",
    query: "phones=full",
    act: phone("Pixel 8", "Camera"),
    wait: 900,
  },
  {
    name: "phone-messages",
    query: "phones=full",
    act: phone("Pixel 8", "Messages"),
    wait: 900,
  },
  {
    name: "phone-contact-add",
    query: "phones=unseen",
    act: phone("Pixel 8", "Contacts", "Add a contact"),
    wait: 900,
  },
  {
    name: "phone-apps",
    query: "scene=apps",
    act: phone("Pixel 8", "Other apps"),
    wait: 900,
  },
  {
    name: "phone-values",
    query: "phones=changed",
    act: phone("Pixel 8", "What apps see"),
    wait: 900,
  },
  {
    name: "phone-values-changed",
    query: "phones=changed",
    act: async (page) => {
      await phone("Pixel 8", "What apps see")(page);
      await page.getByRole("radio", { name: /changed$/ }).click();
    },
    wait: 900,
  },
  {
    name: "phone-values-system",
    query: "phones=changed",
    act: phone("Pixel 8", "What apps see", "System"),
    wait: 900,
  },
  {
    name: "phone-values-sensor",
    query: "phones=unseen",
    act: phone("Pixel 8", "What apps see", "Sensors", "LSM6DSV Acc"),
    wait: 900,
  },
  {
    name: "phone-value-edit",
    query: "phones=changed",
    act: phone("Pixel 8", "What apps see", "Phone", "Model"),
    wait: 900,
  },
  {
    // The value waits for the next start of the two open apps.
    name: "phone-waits",
    query: "scene=apps",
    act: async (page) => {
      await phone("Pixel 8", "What apps see", "Phone", "Model")(page);
      await page.waitForTimeout(400);
      await page.getByRole("textbox", { name: "Model" }).fill("Pixel 9");
      await page.keyboard.press("Enter");
    },
    wait: 1200,
  },
  {
    name: "phone-refused",
    query: "phones=refuses",
    act: async (page) => {
      await phone("Pixel 8", "Battery")(page);
      await page.getByRole("switch", { name: "Battery saver" }).click();
    },
    wait: 1200,
  },
  {
    name: "apps-put",
    query: "scene=apps",
    act: async (page) => {
      await appSheet("Weather")(page);
      await press("^Put on another phone")(page);
    },
    wait: 900,
  },
  {
    name: "apps-wrong-processor",
    query: "scene=apps",
    act: async (page) => {
      await appSheet("Maps")(page);
      await press("^Put on another phone")(page);
      await page.waitForTimeout(300);
      await press("^Work")(page);
    },
    wait: 1600,
  },
  { name: "apps", query: "scene=apps", wait: 1600 },
  {
    name: "apps-small",
    query: "compat=long,starting",
    viewport: { width: 360, height: 640 },
    wait: 1600,
  },
  { name: "apps-empty", query: "compat=empty", wait: 1200 },
  {
    name: "apps-setup",
    query: "compat=downloading&hold=0.4",
    wait: 2600,
  },
  {
    name: "apps-sheet",
    query: "scene=apps",
    act: appSheet("Notes"),
    wait: 900,
  },
  {
    name: "apps-details",
    query: "scene=apps",
    act: async (page) => {
      await appSheet("Notes")(page);
      await press("^Details$")(page);
    },
    wait: 1200,
  },
  {
    name: "apps-reopen",
    query: "scene=apps",
    act: async (page) => {
      await appSheet("Notes")(page);
      await press("^Details$")(page);
      await page.getByRole("switch", { name: "Microphone" }).click();
    },
    wait: 1200,
  },
  {
    name: "apps-adb",
    query: "scene=apps",
    act: async (page) => {
      await appSheet("Weather")(page);
      await press("^Details$")(page);
      await page.getByRole("switch", { name: "Appium and adb" }).click();
      await page.getByRole("button", { name: "Copy the command" }).click();
    },
    wait: 600,
  },
  {
    name: "apps-browser-note",
    query: "compat=no-browser",
    act: tab("Add"),
    wait: 1200,
  },
  {
    name: "apps-browser",
    query: "compat=no-browser&hold=0.5",
    act: openApp("Weather"),
    wait: 4500,
  },
  {
    name: "apps-crash",
    query: "compat=fails",
    act: openApp("Maps"),
    wait: 3200,
  },
  {
    name: "apps-other-download",
    query: "compat=missing-abi",
    act: openApp("Maps"),
    wait: 3200,
  },
  {
    name: "apps-not-here",
    query: "compat=unsupported",
    act: openApp("Maps"),
    wait: 3200,
  },
  ...["folder", "route", "browser"].map((what) => ({
    name: `apps-${what}-missing`,
    query: `compat=${what}-missing`,
    act: openApp("Maps"),
    wait: 3200,
  })),
  {
    name: "apps-arriving",
    query: "scene=apps",
    act: drop("/tmp/puzzle.apk", "/tmp/sudoku.apk"),
    wait: 500,
  },
  { name: "add", query: "scene=apps", act: tab("Add"), wait: 1400 },
  { name: "connect", query: "scene=apps", act: tab("Connect"), wait: 2400 },
  { name: "settings", query: "scene=apps", act: tab("Settings"), wait: 2400 },
  {
    name: "settings-old-emulators",
    query: "old=1",
    act: async (page) => {
      await tab("Settings")(page);
      await page
        .getByText("Emulators from an earlier version")
        .scrollIntoViewIfNeeded();
    },
    wait: 1200,
  },
  {
    name: "settings-old-emulators-ask",
    query: "old=1",
    act: async (page) => {
      await tab("Settings")(page);
      await press("^Delete$")(page);
    },
    wait: 900,
  },
  { name: "proxies", query: "scene=apps", act: route("Proxies"), wait: 900 },
  {
    name: "proxy",
    query: "scene=apps",
    act: route("Proxies", "Berlin"),
    wait: 1200,
  },
  {
    name: "proxy-delete",
    query: "scene=apps",
    act: async (page) => {
      await route("Proxies", "Berlin")(page);
      await press("^Delete the proxy")(page);
      await press("^Delete$")(page);
    },
    wait: 1200,
  },
  {
    name: "ai-clients",
    query: "scene=apps",
    act: async (page) => {
      await tab("Connect")(page);
      await press("^Add to AI clients")(page);
    },
    wait: 1200,
  },
  {
    name: "api-examples",
    query: "scene=apps",
    act: async (page) => {
      await tab("Connect")(page);
      await press("^API examples")(page);
      await press("^Send the List apps")(page);
    },
    wait: 1200,
  },
  {
    name: "palette",
    query: "scene=apps",
    act: press("^Search"),
    wait: 600,
  },
  { name: "setup-apps", query: "scene=fresh", wait: 1600 },
  {
    name: "setup-apps-small",
    query: "scene=fresh",
    viewport: { width: 360, height: 640 },
    wait: 1600,
  },
  {
    // One drop, no press: the files download and the app waits for them.
    name: "setup-apps-downloading",
    query: "scene=fresh&hold=0.46",
    act: drop("/Users/dev/Downloads/Notes.apk"),
    wait: 6000,
  },
  {
    name: "setup-apps-offline",
    query: "scene=fresh&compat=offline",
    act: drop("/Users/dev/Downloads/Notes.apk"),
    wait: 3400,
  },
  {
    name: "setup-apps-cut-off",
    query: "scene=fresh&compat=cut-off&hold=0.4",
    act: drop("/Users/dev/Downloads/Notes.apk"),
    wait: 6000,
  },
  {
    name: "setup-apps-disk",
    query: "scene=fresh&compat=disk-full",
    act: drop("/Users/dev/Downloads/Notes.apk"),
    wait: 3400,
  },
  {
    // The same drop ends in the open app.
    name: "setup-apps-done",
    query: "scene=fresh&speed=20",
    act: async (page) => {
      await drop("/Users/dev/Downloads/Notes.apk")(page);
      await page.waitForSelector(".first-run", {
        state: "detached",
        timeout: 20_000,
      });
      await page.getByRole("button", { name: "Notes, Open" }).waitFor();
    },
    wait: 1200,
  },
  {
    // After "Look around" the grid shows the setup.
    name: "apps-drop-first",
    query: "compat=empty,setup&hold=0.46",
    act: drop("/Users/dev/Downloads/Notes.apk"),
    wait: 6000,
  },
  {
    name: "apps-drop-opens",
    query: "compat=empty,setup&speed=20",
    act: async (page) => {
      await drop("/Users/dev/Downloads/Notes.apk")(page);
      await page
        .getByRole("button", { name: "Notes, Open" })
        .waitFor({ timeout: 20_000 });
    },
    wait: 1200,
  },
  {
    name: "apps-empty-first",
    query: "compat=empty,setup",
    wait: 1600,
  },
  { name: "empty", query: "scene=empty", wait: 1600 },
];

function parseArgs(argv) {
  const args = {
    out: null,
    only: null,
    themes: ["dark", "light"],
    wait: 0,
    main: MAIN,
    url: null,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--only") args.only = argv[++i].split(",");
    else if (arg === "--theme") args.themes = [argv[++i]];
    else if (arg === "--wait") args.wait = Number(argv[++i]);
    else if (arg === "--url") args.url = argv[++i];
    else if (arg === "--size") {
      const [width, height] = argv[++i].split("x").map(Number);
      args.main = { width, height };
    } else if (!args.out) args.out = arg;
  }
  if (!args.out) {
    console.error(
      "usage: node scripts/capture-screens.mjs <out-dir> [--only a,b] [--theme dark|light] [--wait ms] [--size 430x433] [--url http://127.0.0.1:3000]",
    );
    process.exit(2);
  }
  return args;
}

function freePort() {
  return new Promise((resolve, reject) => {
    const server = createServer();
    server.unref();
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
  });
}

async function startDev(port) {
  const child = spawn(
    path.join(root, "node_modules/.bin/next"),
    ["dev", "--turbopack", "-p", String(port), "-H", "127.0.0.1"],
    {
      cwd: root,
      env: { ...process.env, NEXT_TELEMETRY_DISABLED: "1", BROWSER: "none" },
      stdio: ["ignore", "pipe", "pipe"],
      detached: true,
    },
  );
  let log = "";
  child.stdout.on("data", (chunk) => {
    log += chunk;
  });
  child.stderr.on("data", (chunk) => {
    log += chunk;
  });
  const url = `http://127.0.0.1:${port}/`;
  const deadline = Date.now() + 180_000;
  while (Date.now() < deadline) {
    if (child.exitCode !== null) throw new Error(`next dev exited:\n${log}`);
    try {
      const response = await fetch(url);
      if (response.ok) return { child, url };
    } catch {
      // Not up yet.
    }
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
  throw new Error(`next dev did not answer within 3 minutes:\n${log}`);
}

function stopDev(child) {
  if (child.exitCode !== null) return;
  try {
    process.kill(-child.pid, "SIGTERM");
  } catch {
    child.kill("SIGTERM");
  }
}

/**
 * Headless Chromium. When the build that this playwright-core expects is not
 * installed (its download can be blocked), use the newest headless shell in
 * the Playwright cache.
 */
async function launchBrowser() {
  const options = { headless: true };
  try {
    return await chromium.launch(options);
  } catch (error) {
    const executablePath = await newestHeadlessShell();
    if (!executablePath) throw error;
    console.log(`using ${executablePath}`);
    return chromium.launch({ ...options, executablePath });
  }
}

async function newestHeadlessShell() {
  const cache =
    process.platform === "darwin"
      ? path.join(os.homedir(), "Library/Caches/ms-playwright")
      : process.platform === "win32"
        ? path.join(os.homedir(), "AppData/Local/ms-playwright")
        : path.join(os.homedir(), ".cache/ms-playwright");
  const builds = (await readdir(cache).catch(() => []))
    .filter((name) => name.startsWith("chromium_headless_shell-"))
    .sort((a, b) => Number(b.split("-")[1]) - Number(a.split("-")[1]));
  for (const build of builds) {
    const root = path.join(cache, build);
    for (const dir of await readdir(root).catch(() => [])) {
      const binary = path.join(
        root,
        dir,
        process.platform === "win32"
          ? "chrome-headless-shell.exe"
          : "chrome-headless-shell",
      );
      if (existsSync(binary)) return binary;
    }
  }
  return null;
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  const out = path.resolve(args.out);
  await mkdir(out, { recursive: true });
  const scenes = SCENES.filter(
    (scene) => !args.only || args.only.includes(scene.name),
  );

  const { child, url } = args.url
    ? { child: null, url: args.url }
    : await startDev(await freePort());
  const stop = () => {
    if (child) stopDev(child);
  };
  process.on("SIGINT", () => {
    stop();
    process.exit(130);
  });

  let browser;
  try {
    browser = await launchBrowser();
  } catch (error) {
    stop();
    throw error;
  }
  const failures = [];
  try {
    const shots = args.themes.flatMap((theme) =>
      scenes.map((scene) => ({ theme, scene })),
    );
    const worker = async () => {
      for (let shot = shots.shift(); shot; shot = shots.shift()) {
        const { theme, scene } = shot;
        const viewport = scene.viewport ?? args.main;
        const context = await browser.newContext({
          viewport,
          deviceScaleFactor: 2,
          colorScheme: theme,
        });
        await context.addInitScript((value) => {
          try {
            window.localStorage.setItem("theme", value);
          } catch {
            // A storage-less context still renders.
          }
        }, theme);
        const page = await context.newPage();
        const errors = [];
        page.on("pageerror", (error) => errors.push(String(error)));
        page.on("console", (message) => {
          if (message.type() === "error") errors.push(message.text());
        });
        const target = `${url.replace(/\/$/, "")}/?${scene.query ?? ""}`;
        const file = path.join(out, `${scene.name}-${theme}.png`);
        try {
          await page.goto(target, {
            waitUntil: "networkidle",
            timeout: 120_000,
          });
          // The Next.js dev badge is not part of the app.
          await page.addStyleTag({
            content: `nextjs-portal { display: none !important; }`,
          });
          await page.waitForTimeout(1200);
          if (scene.act) await scene.act(page);
          await page.waitForTimeout(Math.max(args.wait, scene.wait ?? 1400));
          await page.screenshot({ path: file });
          console.log(`saved ${path.relative(root, file)}`);
        } catch (error) {
          failures.push(
            `${scene.name}-${theme}: ${error.message.split("\n")[0]}`,
          );
          await page.screenshot({ path: file }).catch(() => undefined);
          console.log(`FAILED ${scene.name}-${theme}`);
        }
        for (const error of errors.slice(0, 4))
          console.log(`  ${scene.name}: ${error.slice(0, 300)}`);
        await context.close();
      }
    };
    await Promise.all(Array.from({ length: PAGES }, worker));
  } finally {
    await browser.close();
    stop();
  }
  if (failures.length > 0) {
    console.error(
      `\n${failures.length} scene(s) failed:\n${failures.join("\n")}`,
    );
    process.exitCode = 1;
  }
}

await main();
