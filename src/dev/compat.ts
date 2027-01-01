/**
 * A fake library of Android apps for `next dev`.
 *
 * `?compat=` picks the state, and several names work together, for example
 * `?compat=long,plain`:
 *
 * - `empty`: no app yet
 * - `starting`: one app starts and stays there
 * - `crashed`: one app ended by itself
 * - `fails`: the next start ends in a crash
 * - `unsupported`, `missing-abi`: the next start needs something else
 * - `long`: names of every length and script, and the longest of the rest
 * - `one`, `many`: a library of 1 app, or of 120
 * - `plain`: no app has an icon yet
 * - `no-browser`: this computer has no browser, and an app that opens needs one
 * - `setup`: the Android files are missing
 * - `downloading`: setup runs, and `?hold=0.4` freezes it there
 * - `cut-off`: the connection is lost at 30 %, and setup waits for it
 * - `setup-failed`, `offline`, `disk-full`: setup ends that way
 * - `slow`: a start is heard late, after a close of the same app
 * - `unread`: the library cannot be read
 *
 * Without a state it holds 12 apps, and two of them run.
 */

import { emit } from "@tauri-apps/api/event";

import type { Backend } from "@/dev/backend";
import { drawIcon, type IconArt } from "@/dev/compat-icons";
import {
  COMPAT_APP_EVENT,
  COMPAT_REMOVED_EVENT,
  COMPAT_SETUP_EVENT,
  type CompatApp,
  type CompatFailure,
  type CompatFailureKind,
  type CompatOptions,
  type CompatSetup,
  type CompatStatus,
} from "@/types/compat";

type Args = Record<string, unknown> | undefined;

/** Every app, shared with the fake phones that they are on. */
export const library = new Map<string, CompatApp>();

const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));

const HOUR = 3_600_000;
const DOWNLOAD_BYTES = 739_000_000;
const INSTALLED_BYTES = 230_000_000;
const BROWSER_BYTES = 201_509_367;

const OPTIONS: CompatOptions = {
  target: { kind: "computer" },
  folder: null,
  theme: "system",
  sound: true,
  notifications: true,
  microphone: false,
  adb: false,
};

const LIBRARY: [string, IconArt, string][] = [
  ["Notes", "notes", "org.example.notes"],
  ["Weather", "weather", "org.example.weather"],
  ["Chess", "chess", "org.example.chess"],
  ["Music", "music", "org.example.music"],
  ["Maps", "maps", "org.example.maps"],
  ["Calendar", "calendar", "org.example.calendar"],
  ["Clock", "clock", "org.example.clock"],
  ["Reader", "reader", "org.example.reader"],
  ["Camera", "camera", "org.example.camera"],
  ["Radio", "radio", "org.example.radio"],
  ["Recipes", "recipes", "org.example.recipes"],
  ["Chat", "chat", "org.example.chat"],
];

const LONG_NAMES = [
  "Privacy Friendly Circuit Training",
  "NextcloudPhotoWidgetConfiguration",
  "X",
  "Электронная библиотека",
  "日本語キーボード",
  "تطبيق المفكرة",
  "Vocabletrainer",
  "CIFS Documents Provider",
  "Notes 2",
  "Audiometry",
  "é",
  "Aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
];

const TRACE = `java.lang.IllegalStateException: No cell provider
\tat org.example.maps.CellSource.open(CellSource.java:41)
\tat org.example.maps.MainActivity.onCreate(MainActivity.java:88)
\tat android.app.Activity.performCreate(Activity.java:9002)`;

const failure = (
  kind: CompatFailureKind,
  message: string,
  extra: Partial<CompatFailure> = {},
): CompatFailure => ({
  kind,
  message,
  abi: null,
  phoneIds: [],
  detail: null,
  ...extra,
});

const CRASH = failure("crashed", "The app stopped by itself.", {
  detail: TRACE,
});

/** The scenes of a computer where nothing is installed. */
const FRESH: ReadonlySet<string> = new Set([
  "fresh",
  "downloading",
  "fail-accel",
  "fail-disk",
  "fail-offline",
  "fail-download",
]);

export function compatHandlers(
  backend: Backend,
  params: URLSearchParams,
): Record<string, (args: Args) => unknown> {
  const asked = new Set(
    (params.get("compat") ?? "").split(",").filter(Boolean),
  );
  const fresh = FRESH.has(backend.scene);
  const has = (name: string) => asked.has(name);
  const offline = has("offline") || backend.scene === "fail-offline";
  const diskFull = has("disk-full") || backend.scene === "fail-disk";
  const breaks = has("setup-failed") || backend.scene === "fail-download";
  const missing =
    has("setup") || has("downloading") || offline || diskFull || breaks;

  const apps = library;
  const phones = new Set(
    (params.get("phones") ?? "").split(",").filter(Boolean),
  );
  let serial = 0;

  const make = (
    name: string,
    pkg: string,
    icon: string | null,
    age: number,
    phoneId = "phone-1",
  ): CompatApp => {
    serial += 1;
    return {
      id: `app-${serial}`,
      phoneId,
      name,
      package: pkg,
      version: `${1 + (serial % 4)}.${serial % 10}.2`,
      versionCode: 100 + serial,
      icon,
      sizeBytes: 4_200_000 + serial * 3_100_000,
      addedAt: Date.now() - age,
      lastOpenedAt: age > HOUR ? Date.now() - age / 2 : null,
      state: "stopped",
      settingUp: false,
      options: { ...OPTIONS },
      adbAddress: null,
      needsRestart: false,
      failure: null,
    };
  };

  const filled = (async () => {
    if (has("empty") || fresh || backend.scene === "empty") return;
    for (const [index, [name, art, pkg]] of LIBRARY.entries()) {
      const icon =
        has("plain") || (has("long") && index % 3 === 1)
          ? null
          : await drawIcon(art);
      const app = make(
        has("long") ? LONG_NAMES[index] : name,
        pkg,
        icon,
        (LIBRARY.length - index) * HOUR * 20,
      );
      apps.set(app.id, app);
    }
    const [notes, , , music, maps, , , reader] = [...apps.values()];
    // Some apps are on the other phones too, with data of their own.
    if (!phones.has("one"))
      for (const [index, phoneId] of [
        [0, "phone-2"],
        [11, "phone-2"],
        [8, "phone-2"],
        [1, "phone-3"],
      ] as const) {
        const [name, art, pkg] = LIBRARY[index];
        const app = make(name, pkg, await drawIcon(art), HOUR, phoneId);
        apps.set(app.id, app);
      }
    if (phones.has("bare"))
      for (const app of [...apps.values()])
        if (app.phoneId === "phone-1") apps.delete(app.id);
    if (has("one")) {
      for (const app of [...apps.values()].slice(1))
        if (app.phoneId === "phone-1") apps.delete(app.id);
    }
    if (has("many")) {
      for (let copy = 2; copy <= 10; copy += 1)
        for (const [name, art, pkg] of LIBRARY) {
          const app = make(`${name} ${copy}`, pkg, await drawIcon(art), 0);
          app.addedAt += serial;
          apps.set(app.id, app);
        }
    }
    if (has("long")) {
      notes.package =
        "org.secuso.privacyfriendlycircuittraining.widget.configuration.debug";
      notes.version = "2026.12.31-nightly.20261231+g86f580bdeadbeef";
      notes.sizeBytes = 48_318_382_080;
      notes.failure = CRASH;
    }
    if (!missing) {
      notes.state = "running";
      music.state = "running";
      notes.options.folder = has("long")
        ? "/Users/dev/Documents/Scans and receipts of the household, 2019 to 2026"
        : "/Users/dev/Documents/Notes";
      notes.needsRestart = has("long");
      if (has("starting")) reader.state = "starting";
      if (has("crashed")) maps.failure = CRASH;
    }
  })();

  let setup: CompatSetup = { state: "idle" };
  let ready = !fresh && !missing;
  let lacksBrowser = has("no-browser") || fresh;
  let abis = ["arm64-v8a", "armeabi-v7a"];
  let run = 0;

  const send = (app: CompatApp) => emit(COMPAT_APP_EVENT, structuredClone(app));
  const sendSetup = async (next: CompatSetup) => {
    setup = next;
    await emit(COMPAT_SETUP_EVENT, next);
  };

  const find = (args: Args): CompatApp => {
    const app = apps.get(String(args?.id));
    if (!app) throw failure("not_found", "This app is not in the library.");
    return app;
  };

  const status = (): CompatStatus => ({
    ready,
    supported: true,
    downloadBytes: offline ? null : ready ? 0 : DOWNLOAD_BYTES,
    browserBytes: lacksBrowser ? BROWSER_BYTES : null,
    browserTerms: lacksBrowser ? "https://www.google.com/chrome/terms/" : null,
    installedBytes: INSTALLED_BYTES,
    freeBytes: diskFull ? 310_000_000 : 212_000_000_000,
    abis,
    version: ready ? "0.4.0" : null,
    setup,
  });

  const fail = async (kind: CompatFailureKind, message: string) => {
    await sendSetup({ state: "failed", failure: failure(kind, message) });
    await waiting(false);
  };

  async function runSetup(abi: string | null) {
    run += 1;
    const mine = run;
    const live = () => run === mine;
    const browser = lacksBrowser ? BROWSER_BYTES : 0;
    const total = browser + (abi ? 46_000_000 : ready ? 0 : DOWNLOAD_BYTES);
    if (diskFull)
      return fail("disk_space", "Setup needs 2 GB and this disk has 310 MB.");
    await sendSetup({
      state: "running",
      stage: "program",
      done: 0,
      total,
      rate: null,
      offline: false,
    });
    await sleep(400);
    if (offline)
      return live() ? fail("network", "There is no connection.") : undefined;
    // About 48 MB a second, with the time compressed four times.
    const rate = 48_000_000 * backend.speed;
    for (let done = 0; done < total; done += rate) {
      if (!live()) return;
      const share = done / total;
      const frozen = backend.hold !== null && share >= backend.hold;
      if (breaks && share > 0.4)
        return fail("network", "The download stopped: connection reset.");
      await sendSetup({
        state: "running",
        stage: "download",
        done,
        total,
        rate,
        offline: has("cut-off") && share >= 0.3,
      });
      await sleep(250);
      if (frozen) done -= rate;
    }
    for (const stage of ["verify", "unpack", "prepare"] as const) {
      for (let step = 0; step < 3; step += 1) {
        if (!live()) return;
        await sendSetup({
          state: "running",
          stage,
          done: step,
          total: 3,
          rate: null,
          offline: false,
        });
        await sleep(200 / backend.speed);
      }
    }
    if (!live()) return;
    ready = true;
    lacksBrowser = false;
    if (abi) abis = [...abis, abi];
    await sendSetup({ state: "done" });
    await waiting(false);
  }

  /** The app shows a web page: it closes, gets a browser and opens again. */
  async function bringBrowser(app: CompatApp) {
    await sleep(700);
    app.state = "stopped";
    app.settingUp = true;
    await send(app);
    await runSetup(null);
    app.state = "running";
    await send(app);
  }

  /** What an app needs is on its way, or here. */
  async function waiting(settingUp: boolean) {
    for (const app of apps.values()) {
      if (app.settingUp === settingUp) continue;
      app.settingUp = settingUp;
      await send(app);
    }
  }

  if (has("downloading")) void filled.then(() => runSetup(null));
  const lacks = (
    [
      ["folder-missing", "folder_missing", "The folder is not there."],
      ["device-missing", "device_missing", "The emulator is not there."],
      ["route-missing", "route_missing", "The proxy is not there."],
      [
        "browser-missing",
        "browser_missing",
        "Its web pages need Google Chrome, Chromium, Microsoft Edge or Brave. Install one of them, then open the app again.",
      ],
    ] as const
  ).find(([name]) => has(name));
  let refuses =
    has("fails") || has("unsupported") || has("missing-abi") || !!lacks;

  const stopped = async (app: CompatApp, reason: CompatFailure) => {
    app.state = "stopped";
    app.failure = reason;
    await send(app);
    throw reason;
  };

  return {
    compat_status: () => structuredClone(status()),
    compat_licence: () => ({
      id: "android-sdk-license",
      text: "Terms and Conditions\n\nThis is the text of the Android licence in the dev harness.",
    }),
    compat_setup: (args) => {
      if (args?.acceptLicence !== true)
        throw failure("other", "The licence is not accepted.");
      void waiting(true);
      void runSetup((args?.abi as string | null) ?? null);
      return null;
    },
    compat_cancel_setup: async () => {
      run += 1;
      await sendSetup({ state: "idle" });
      await waiting(false);
      return null;
    },
    compat_apps: async () => {
      if (has("unread"))
        throw failure("other", "The file library.json is damaged.");
      await filled;
      return structuredClone([...apps.values()]);
    },
    compat_plan: (args) => {
      const paths = (args?.paths as string[]) ?? [];
      const isApp = (path: string) => /\.(apk|apks|xapk|apkm|zip)$/i.test(path);
      const sets = new Map<string, string[]>();
      for (const path of paths.filter(isApp)) {
        // `chess.config.en.apk` is a split of `chess.apk`.
        const key = path.replace(/(\.config\.[^/]*)?\.\w+$/, "");
        sets.set(key, [...(sets.get(key) ?? []), path]);
      }
      return {
        apps: [...sets.values()],
        ignored: paths.filter((path) => !isApp(path)),
      };
    },
    compat_add: async (args) => {
      await filled;
      const path = String((args?.paths as string[])?.[0] ?? "");
      const file = path.split("/").at(-1) ?? "";
      const name = file.replace(/\.\w+$/, "").split(/[._]/)[0];
      await sleep(900);
      if (/broken/i.test(file))
        throw failure("not_an_app", "This file is not an Android app.");
      const title = name.charAt(0).toUpperCase() + name.slice(1);
      const phoneId = String(args?.phoneId ?? "phone-1");
      if (/intel/i.test(file))
        throw failure(
          "wrong_processor",
          "It has code for Intel processors only, and a phone has one from Arm.",
          { phoneIds: [] },
        );
      const old = [...apps.values()].find(
        (app) => app.name === title && app.phoneId === phoneId,
      );
      if (old) return { app: structuredClone(old), outcome: "exists" };
      const art = LIBRARY.find(([known]) => known === title)?.[1] ?? "chat";
      const app = make(
        title,
        `org.example.${name.toLowerCase()}`,
        await drawIcon(art),
        0,
        phoneId,
      );
      app.settingUp = args?.setUp === true && !ready;
      apps.set(app.id, app);
      await send(app);
      if (app.settingUp && setup.state !== "running") void runSetup(null);
      return { app: structuredClone(app), outcome: "added" };
    },
    compat_open: async (args) => {
      const app = find(args);
      if (!ready)
        throw failure("setup_needed", "The Android files are missing.");
      if (has("slow")) await sleep(2500);
      if (app.state === "running") return null;
      app.failure = null;
      app.state = "starting";
      await send(app);
      await sleep(1600 / backend.speed);
      if (app.state !== "starting")
        throw failure("cancelled", "The start was cancelled.");
      if (app.options.target.kind === "device") {
        app.state = "stopped";
        app.lastOpenedAt = Date.now();
        await send(app);
        return null;
      }
      if (refuses) {
        refuses = false;
        if (lacks) return stopped(app, failure(lacks[1], lacks[2]));
        if (has("missing-abi"))
          return stopped(
            app,
            failure("missing_abi", "This app needs the x86_64 libraries.", {
              abi: "x86_64",
            }),
          );
        if (has("unsupported"))
          return stopped(
            app,
            failure("unsupported", "The app needs Google Play services."),
          );
        return stopped(app, CRASH);
      }
      app.state = "running";
      app.needsRestart = false;
      app.lastOpenedAt = Date.now();
      await send(app);
      if (lacksBrowser) void bringBrowser(app);
      return null;
    },
    compat_close: async (args) => {
      const app = find(args);
      if (app.state === "stopped") return null;
      app.state = "closing";
      await send(app);
      await sleep(500);
      app.state = "stopped";
      app.needsRestart = false;
      await send(app);
      return null;
    },
    compat_remove: async (args) => {
      const app = find(args);
      apps.delete(app.id);
      await emit(COMPAT_REMOVED_EVENT, app.id);
      return null;
    },
    compat_duplicate: async (args) => {
      const app = find(args);
      await sleep(500);
      const wanted = args?.phoneId as string | null;
      // Maps stands for an app that the second phone cannot run.
      if (wanted === "phone-2" && app.name === "Maps")
        throw failure(
          "wrong_processor",
          "It has code for 32-bit processors only, and this phone has none.",
          { phoneIds: ["phone-3"] },
        );
      const phoneId =
        wanted ??
        (
          (await backend.invoke("phone_create", {
            modelId: "google-pixel-8",
          })) as { id: string }
        ).id;
      const there = [...apps.values()].find(
        (entry) => entry.package === app.package && entry.phoneId === phoneId,
      );
      if (there) return structuredClone(there);
      const copy: CompatApp = {
        ...structuredClone(app),
        ...make(app.name, app.package, app.icon, 0, phoneId),
      };
      apps.set(copy.id, copy);
      await send(copy);
      return structuredClone(copy);
    },
    compat_rename: async (args) => {
      const app = find(args);
      await sleep(250);
      app.name = String(args?.name).trim();
      await send(app);
      return structuredClone(app);
    },
    compat_set_options: async (args) => {
      const app = find(args);
      const next = args?.options as CompatOptions;
      await sleep(250);
      if (next.folder && /missing/i.test(next.folder))
        throw failure("not_found", "This folder does not exist.");
      const waits =
        next.folder !== app.options.folder ||
        next.sound !== app.options.sound ||
        next.notifications !== app.options.notifications ||
        next.microphone !== app.options.microphone ||
        next.adb !== app.options.adb ||
        (next.theme !== app.options.theme && next.theme === "system");
      app.options = structuredClone(next);
      app.adbAddress = next.adb
        ? `127.0.0.1:${47500 + [...apps.keys()].indexOf(app.id)}`
        : null;
      if (app.state === "running" && waits) app.needsRestart = true;
      await send(app);
      return structuredClone(app);
    },
    compat_screenshot: () => "/Users/dev/Pictures/EmuFleet/notes.png",
  };
}
