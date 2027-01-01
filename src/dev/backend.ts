/**
 * A fake backend for `next dev` in a plain browser. It answers the commands
 * the screens call with fixture data and emits the events a real run would.
 * Scenes (`?scene=`) pick the state: a working fleet, a fresh install, a
 * setup in progress or one of its failures.
 */

import type { Channel } from "@tauri-apps/api/core";
import { emit } from "@tauri-apps/api/event";

import { type ArtKind, drawScreen } from "@/dev/art";
import { compatHandlers } from "@/dev/compat";
import { deviceExtraHandlers } from "@/dev/extras";
import {
  ART,
  apiRequests,
  fleet,
  images,
  LICENCE_TEXT,
  PLANNED,
  PRESETS,
  SDK_PATH,
} from "@/dev/fixtures";
import { folderHandlers } from "@/dev/folder";
import { extraHandlers } from "@/dev/handlers";
import { keymapHandlers } from "@/dev/keymap";
import { macroHandlers } from "@/dev/macros";
import { phoneHandlers } from "@/dev/phones";
import type { Device, DeviceStatusEvent } from "@/types/device";
import type { RotationState } from "@/types/sensors";

export type Scene =
  | "fleet"
  | "fresh"
  | "downloading"
  | "fail-accel"
  | "fail-disk"
  | "fail-offline"
  | "fail-download"
  | "finish"
  | "empty";

type Args = Record<string, unknown> | undefined;
type Handler = (args: Args) => unknown;

export interface Backend {
  scene: Scene;
  devices: Device[];
  sdkReady: boolean;
  /** Freeze setup downloads at this share, for still captures. */
  hold: number | null;
  /** Download speed multiplier (`?speed=`), for motion captures. */
  speed: number;
  invoke: (cmd: string, args: Args) => Promise<unknown>;
  emitStatus: (device: Device) => void;
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

const unhandled = new Set<string>();

export function createBackend(scene: Scene, params: URLSearchParams): Backend {
  const fresh = [
    "fresh",
    "downloading",
    "fail-accel",
    "fail-disk",
    "fail-offline",
    "fail-download",
  ].includes(scene);
  const holdParam = params.get("hold");
  const backend: Backend = {
    scene,
    devices: fresh || scene === "finish" || scene === "empty" ? [] : fleet(),
    sdkReady: !fresh,
    hold: holdParam ? Number(holdParam) : scene === "downloading" ? 0.46 : null,
    speed: Number(params.get("speed") ?? 1) || 1,
    invoke: async () => null,
    emitStatus: () => {},
  };

  const streams = new Map<string, { channel: Channel<unknown>; seq: number }>();
  /** The devices that lie on their side. */
  const turned = new Set<string>();
  const rotationOf = (id: string): RotationState => ({
    rotation: turned.has(id) ? "landscape" : "portrait",
    rollRadians: 0,
    persistentOrientation: "portrait",
    screen: { kind: "follows" },
  });

  backend.emitStatus = (device: Device) => {
    const event: DeviceStatusEvent = {
      id: device.id,
      status: device.status,
      port: device.port,
      error_message: device.error_message,
      boot:
        device.status === "stopped"
          ? null
          : {
              serial: `emulator-${device.port}`,
              unauthorized: false,
              transport_online: true,
              system_boot_completed: device.status === "running",
              boot_animation_stopped: device.status === "running",
              package_manager_ready: device.status === "running",
            },
      stalled_at: null,
    };
    if (device.id === "tablet" && device.status === "booting" && event.boot) {
      event.boot.system_boot_completed = true;
    }
    void emit("device-status", event);
  };

  const find = (id: unknown) =>
    backend.devices.find((device) => device.id === id) ?? null;

  const sdk = () => ({
    sdk_path: backend.sdkReady ? SDK_PATH : null,
    has_tools: backend.sdkReady,
    has_emulator: backend.sdkReady,
    has_adb: backend.sdkReady,
    ready: backend.sdkReady,
    missing: backend.sdkReady ? [] : ["emulator", "platform-tools (adb)"],
    managed_path: SDK_PATH,
  });

  const handlers: Record<string, Handler> = {
    ...extraHandlers(backend),
    ...keymapHandlers(),
    ...folderHandlers(params),
    ...compatHandlers(backend, params),
    ...phoneHandlers(backend, params),
    ...macroHandlers(backend),
    ...deviceExtraHandlers(backend, params),
    sdk_status: sdk,
    list_devices: () => backend.devices.map((d) => ({ ...d })),
    device_store_warning: () => null,
    refresh_device_status: () =>
      backend.devices
        .filter((d) => d.status !== "stopped")
        .map((d) => {
          backend.emitStatus(d);
          return null;
        })
        .filter(Boolean),
    list_device_presets: () => PRESETS,
    installs_in_flight_cmd: () => [],
    interrupted_installs_cmd: () =>
      scene === "fail-download"
        ? [
            {
              package: PLANNED[2].path,
              bytes: 812_000_000,
              total: PLANNED[2].size,
              paused: false,
            },
          ]
        : [],
    missing_device_images_cmd: () => [],
    setup_status_cmd: () => ({ running: false, last: null }),
    setup_preview_cmd: async () => {
      await sleep(260);
      if (scene === "fail-offline")
        return {
          packages: [],
          download_bytes: 0,
          images: [],
          create_device: true,
          free_bytes: 212_000_000_000,
          blocker: {
            kind: "network",
            message:
              "main manifest: error sending request for url (https://dl.google.com/android/repository/repository2-3.xml)",
            needed_bytes: null,
            free_bytes: null,
          },
        };
      const packages = backend.sdkReady
        ? scene === "finish"
          ? []
          : []
        : PLANNED.map((p) => ({ ...p }));
      return {
        packages,
        download_bytes: packages.reduce((sum, p) => sum + p.size, 0),
        images: backend.sdkReady
          ? []
          : [
              {
                package: PLANNED[2].path,
                api_level: 36,
                size: PLANNED[2].size,
                default: true,
              },
              {
                package: "system-images;android-35;google_apis;arm64-v8a",
                api_level: 35,
                size: 1_589_000_000,
                default: false,
              },
              {
                package: "system-images;android-34;google_apis;arm64-v8a",
                api_level: 34,
                size: 1_492_000_000,
                default: false,
              },
            ],
        create_device: true,
        free_bytes: scene === "fail-disk" ? 1_420_000_000 : 212_000_000_000,
        blocker:
          scene === "fail-accel"
            ? {
                kind: "no_acceleration",
                message:
                  "Hardware virtualization is off. The emulator needs it to run Android at full speed.",
                needed_bytes: null,
                free_bytes: null,
              }
            : scene === "fail-disk"
              ? {
                  kind: "disk_space",
                  message:
                    "Setup needs about 4.1 GB of free disk and this disk has 1.3 GB.",
                  needed_bytes: 4_400_000_000,
                  free_bytes: 1_420_000_000,
                }
              : null,
      };
    },
    setup_licenses_cmd: () => [
      {
        id: "android-sdk-license",
        license_type: "text",
        text: LICENCE_TEXT,
        hash: "24333f8a63b6825ea9c5514f83c2829b004d1fee",
        accepted: false,
        packages: ["platform-tools", "emulator", PLANNED[2].path],
      },
    ],
    auto_setup_cmd: async () => runSetup(backend),
    cancel_bootstrap_cmd: () => {
      cancelled = true;
      return 1;
    },
    list_images_detailed_cmd: () => ({
      images: images(!backend.sdkReady),
      repository_unreachable: false,
      warning: null,
    }),
    list_installed_images_cmd: () =>
      images(!backend.sdkReady).filter((image) => image.installed),
    host_capabilities: () => ({
      platform: "macos",
      arch: "aarch64",
      sdk_present: backend.sdkReady,
      accel: {
        state: "accelerated",
        hypervisor: "Hypervisor.framework",
        reason: "Hypervisor.framework is available.",
        check_code: 0,
        check_message: null,
      },
      gpu: {
        mode: "host",
        headless_mode: "swiftshader_indirect",
        is_software_fallback: false,
        reason: "The host GPU renders the devices.",
        supported_modes: ["host", "swiftshader_indirect", "auto"],
        modes_enumerated: true,
        why_not_auto: "",
      },
      cpu_info: ["Apple M4 Max", "16 cores"],
      window_manager: null,
      desktop_env: null,
      emulator_check_available: backend.sdkReady,
      emulator_revision: backend.sdkReady ? "36.1.9" : null,
      recommended_abi: "arm64-v8a",
      userdata_is_qcow2: true,
      warnings: [],
    }),
    emulator_features: () => ({
      source_path: null,
      loaded: true,
      flags: {},
      error: null,
    }),
    sdk_host_support_cmd: () => hostSupport(),
    sdk_host_support_offline_cmd: () => hostSupport(),
    api_status: () => ({
      enabled: true,
      running: true,
      port: 47321,
      url: "http://127.0.0.1:47321",
      mcp_url: "http://127.0.0.1:47321/mcp",
      token_present: true,
      token_path: "~/Library/Application Support/EmuFleet/api-token",
      error: null,
      requests_served: 1284,
      started_at: new Date(Date.now() - 3_600_000).toISOString(),
      bridge_path: "/Applications/EmuFleet.app/Contents/MacOS/emufleet-mcp",
      app_path: "/Applications/EmuFleet.app/Contents/MacOS/EmuFleet",
      launch_from_bridge: true,
      clients_use_bridge: true,
    }),
    api_recent_requests: () => apiRequests(),
    start_device: async (args) => {
      const device = find(args?.id);
      if (!device) throw "No such device";
      device.status = "booting";
      device.boot_started_at = new Date().toISOString();
      backend.emitStatus(device);
      await sleep(400);
      setTimeout(() => {
        device.status = "running";
        device.boot_started_at = null;
        backend.emitStatus(device);
      }, 4200);
      return null;
    },
    stop_device: async (args) => {
      const device = find(args?.id);
      if (!device) throw "No such device";
      device.status = "stopping";
      backend.emitStatus(device);
      await sleep(700);
      device.status = "stopped";
      backend.emitStatus(device);
      return null;
    },
    start_device_stream: (args) => {
      const id = String(args?.deviceId);
      const channel = args?.channel as Channel<unknown>;
      streams.set(id, { channel, seq: 0 });
      void pump(id);
      return null;
    },
    stop_device_stream: (args) => {
      streams.delete(String(args?.deviceId));
      return null;
    },
    stop_all_device_streams: () => {
      streams.clear();
      return null;
    },
    set_stream_rate: () => null,
    get_rotation: (args) => rotationOf(String(args?.deviceId)),
    set_orientation: (args) => {
      const id = String(args?.deviceId);
      if (args?.rotation === "portrait") turned.delete(id);
      else turned.add(id);
      return rotationOf(id);
    },
  };

  /** Send the device's screen, then keep the stream alive. */
  async function pump(id: string) {
    const stream = streams.get(id);
    if (!stream) return;
    const device = find(id);
    const preset =
      PRESETS.find((p) => p.id === device?.preset_id) ?? PRESETS[0];
    const scale = Math.min(1, 640 / preset.width);
    const upright = {
      width: Math.round(preset.width * scale),
      height: Math.round(preset.height * scale),
    };
    const kinds = ART[id] ?? ["home"];
    let turn = 0;
    while (streams.get(id) === stream) {
      const kind: ArtKind = kinds[turn % kinds.length];
      const sideways = turned.has(id);
      const width = sideways ? upright.height : upright.width;
      const height = sideways ? upright.width : upright.height;
      const source = sideways
        ? { width: preset.height, height: preset.width }
        : preset;
      const png = await drawScreen(kind, width, height);
      if (streams.get(id) !== stream) return;
      stream.seq += 1;
      send(stream, frame(stream.seq, "png", width, height, source, png));
      // Unchanged frames, so the picture is not marked stale.
      for (let i = 0; i < 12; i += 1) {
        await sleep(500);
        if (streams.get(id) !== stream) return;
        if (turned.has(id) !== sideways) break;
        stream.seq += 1;
        send(stream, frame(stream.seq, "unchanged", 0, 0, source));
      }
      turn += 1;
    }
  }

  backend.invoke = async (cmd, args) => {
    const handler = handlers[cmd];
    if (handler) return handler(args);
    if (cmd.startsWith("plugin:")) return null;
    // A list the fixtures do not fill is empty, as on a fresh install.
    if (cmd.startsWith("list_")) return [];
    if (!unhandled.has(cmd)) {
      unhandled.add(cmd);
      console.debug(`[dev] unhandled command ${cmd}`, args);
    }
    return null;
  };

  return backend;
}

function send(stream: { channel: Channel<unknown> }, buffer: ArrayBuffer) {
  const handler = stream.channel.onmessage as (message: unknown) => void;
  handler(buffer);
}

function frame(
  seq: number,
  pixels: "unchanged" | "png",
  width: number,
  height: number,
  preset: { width: number; height: number },
  body: Uint8Array = new Uint8Array(),
): ArrayBuffer {
  const buffer = new ArrayBuffer(48 + body.byteLength);
  const view = new DataView(buffer);
  view.setUint8(0, 1);
  view.setUint8(1, pixels === "unchanged" ? 0 : 1);
  view.setUint32(4, 1, true);
  view.setUint32(8, seq, true);
  view.setUint32(12, width, true);
  view.setUint32(16, height, true);
  view.setUint32(20, preset.width, true);
  view.setUint32(24, preset.height, true);
  view.setUint32(28, body.byteLength, true);
  view.setUint32(32, 18, true);
  view.setUint32(36, 0, true);
  view.setFloat32(40, 2, true);
  view.setFloat32(44, 2, true);
  new Uint8Array(buffer, 48).set(body);
  return buffer;
}

function hostSupport() {
  return {
    host_os: "macos",
    host_arch: "aarch64",
    emulator_available: true,
    adb_arch_mismatch: false,
    blockers: [],
    warnings: [],
  };
}

/* -------------------------------------------------------------------------
 * Setup
 * ---------------------------------------------------------------------- */

let cancelled = false;

async function stage(
  stage: string,
  message: string,
  packages: unknown[] = [],
  failure: unknown = null,
) {
  await emit("setup-stage", { stage, message, packages, failure });
}

async function progress(
  pkg: string,
  phase: string,
  bytes: number | null,
  total: number | null,
) {
  await emit("package-progress", {
    package: pkg,
    phase,
    bytes,
    total,
    message: "",
  });
}

async function runSetup(backend: Backend) {
  cancelled = false;
  const scene = backend.scene;
  await stage("checking_host", "Checking this computer");
  await sleep(700);
  if (scene === "fail-accel") {
    const message =
      "Hardware virtualization is off. The emulator needs it to run Android at full speed.";
    await stage("failed", message, [], {
      kind: "no_acceleration",
      message,
      needed_bytes: null,
      free_bytes: null,
    });
    throw message;
  }
  if (scene === "fail-offline") {
    const message =
      "main manifest: error sending request for url (https://dl.google.com/android/repository/repository2-3.xml)";
    await stage("failed", message, [], {
      kind: "network",
      message,
      needed_bytes: null,
      free_bytes: null,
    });
    throw message;
  }
  if (scene === "fail-disk") {
    const message =
      "Setup needs about 4.1 GB of free disk and this disk has 1.3 GB.";
    await stage("failed", message, [], {
      kind: "disk_space",
      message,
      needed_bytes: 4_400_000_000,
      free_bytes: 1_420_000_000,
    });
    throw message;
  }
  const packages = PLANNED.map((p) => ({ ...p }));
  await stage("downloading", "Downloading", packages);
  // Simulated network: about 48 MB/s, time compressed four times.
  const rate = 48 * 1024 * 1024 * backend.speed;
  const tick = 250;
  const sizes = packages.map((p) => p.size);
  const done = packages.map(() => 0);
  const total = sizes.reduce((a, b) => a + b, 0);
  for (const pkg of packages) await progress(pkg.path, "queued", 0, pkg.size);
  for (;;) {
    if (cancelled) {
      await stage("failed", "Setup was cancelled.");
      throw "install cancelled";
    }
    const sum = done.reduce((a, b) => a + b, 0);
    const holdAt = backend.hold;
    if (holdAt !== null && sum / total >= holdAt) {
      // Keep the rate alive while frozen.
      for (const [i, pkg] of packages.entries())
        if (done[i] < sizes[i])
          await progress(pkg.path, "download", done[i], sizes[i]);
      await sleep(tick);
      continue;
    }
    if (scene === "fail-download" && sum / total > 0.44) {
      const message =
        "Download of system-images;android-36;google_apis;arm64-v8a stopped: connection reset by peer";
      await progress(PLANNED[2].path, "failed", done[2], sizes[2]);
      await stage("failed", message, [], {
        kind: "download",
        message,
        needed_bytes: null,
        free_bytes: null,
      });
      throw message;
    }
    let budget = ((rate * tick) / 1000) * 4;
    let active = 0;
    for (const [i, pkg] of packages.entries()) {
      if (done[i] >= sizes[i]) continue;
      if (active >= 2) break;
      active += 1;
      const step = Math.min(
        sizes[i] - done[i],
        budget / 2 + (i === 2 ? budget / 2 : 0),
      );
      budget -= step;
      done[i] += step;
      if (done[i] >= sizes[i]) {
        await progress(pkg.path, "extract", sizes[i], sizes[i]);
        await sleep(300);
        await progress(pkg.path, "done", sizes[i], sizes[i]);
      } else {
        await progress(pkg.path, "download", done[i], sizes[i]);
      }
    }
    if (done.every((d, i) => d >= sizes[i])) break;
    await sleep(tick);
  }
  backend.sdkReady = true;
  await stage("creating_device", "Creating Pixel 10 with Android 36");
  await sleep(900);
  const created: Device = {
    ...fleet()[0],
    id: "first",
    display_name: "Pixel 10",
    preset_id: "google-pixel-10-2025",
    status: "stopped",
    port: 5554,
  };
  backend.devices = [created];
  await stage("ready", "Your first device is ready.");
  return {
    sdk_path: SDK_PATH,
    installed_packages: packages.map((p) => p.path),
    image: PLANNED[2].path,
    image_installed: true,
    created_device_id: created.id,
    device_count: 1,
    warnings: [],
  };
}
