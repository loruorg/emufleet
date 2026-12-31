/**
 * Fixture answers for pause, eco mode, the device window and the device
 * extras. `?paused=a,b` starts those devices paused, `?eco=1` turns eco mode
 * on, `?background=a` shows a device in the background, `?fullscreen=1`
 * opens a device window in full screen, `?solid=1` shows it without a
 * compositor, and `?status=stopped` gives its device that status.
 */

import { emit } from "@tauri-apps/api/event";

import type { Backend } from "@/dev/backend";
import type { DeviceStatus } from "@/types/device";

type Args = Record<string, unknown> | undefined;

const list = (value: string | null) =>
  (value ?? "").split(",").filter((id) => id.length > 0);

export function deviceExtraHandlers(
  backend: Backend,
  params: URLSearchParams,
): Record<string, (args: Args) => unknown> {
  const paused = new Set(list(params.get("paused")));
  const eco = {
    ecoMode: params.get("eco") === "1",
    fpsLimits: { fold: 10 } as Record<string, number>,
  };
  const background = list(params.get("background"));
  const prefs = {
    pinned: params.get("pinned") === "1",
    fullScreen: params.get("fullscreen") === "1",
  };
  let cameras = {
    front: { kind: "emulated" },
    back: { kind: "virtualScene" },
  } as Record<string, unknown>;

  const setPaused = (id: unknown, on: boolean) => {
    const key = String(id);
    if (on) paused.add(key);
    else paused.delete(key);
    void emit("device-paused", { id: key, paused: on });
  };

  return {
    paused_devices: () => [...paused],
    pause_device: (args) => setPaused(args?.id, true),
    resume_device: (args) => setPaused(args?.id, false),
    eco_settings: () => ({ ...eco }),
    set_eco_mode: (args) => {
      eco.ecoMode = Boolean(args?.on);
      return { ...eco };
    },
    set_device_fps_limit: (args) => {
      const id = String(args?.id);
      if (typeof args?.fps === "number") eco.fpsLimits[id] = args.fps;
      else delete eco.fpsLimits[id];
      return { ...eco, fpsLimits: { ...eco.fpsLimits } };
    },
    eco_levels: () =>
      backend.devices
        .filter((device) => device.status === "running")
        .map((device) => ({
          id: device.id,
          level: background.includes(device.id) ? "background" : "normal",
        })),
    device_window_target: () => {
      const deviceId = params.get("device") ?? "checkout";
      const status = params.get("status") as DeviceStatus | null;
      const device = backend.devices.find((item) => item.id === deviceId);
      if (device && status) device.status = status;
      return {
        deviceId,
        start: false,
        floats: params.get("solid") !== "1",
        pageEdges: true,
        corner: null,
      };
    },
    fit_device_window: () => null,
    device_screen_corners: (args) => (args?.id === "tablet" ? 0 : 0.145),
    take_screenshot: (args) => ({
      deviceId: String(args?.id),
      deviceLabel: "Checkout QA",
      serial: "emulator-5554",
      source: "device",
      capturedAt: "20261219-102400",
      bytes: 1_284_000,
      width: 1280,
      height: 2856,
      path: "/Users/dev/Pictures/EmuFleet/Checkout-QA-20261219-102400.png",
    }),
    drag_device_window_edge: () => null,
    show_device_controls: () => null,
    device_window_prefs: () => ({ ...prefs }),
    sync_device_window_prefs: () => ({ ...prefs }),
    set_device_window_prefs: (args) => {
      Object.assign(prefs, args?.prefs ?? {});
      return { ...prefs };
    },
    shake_device: () => null,
    open_device_link: () => null,
    device_cameras: () => cameras,
    set_device_cameras: (args) => {
      cameras = (args?.cameras as Record<string, unknown>) ?? cameras;
      return cameras;
    },
    list_webcams: () => [{ id: "webcam0", name: "FaceTime HD Camera" }],
    // The hardware section that holds the camera rows.
    read_device_hardware: (args) => ({
      avd_path: `/Users/dev/Library/Application Support/EmuFleet/devices/${String(args?.id)}.avd`,
      settings: {
        ram_mb: 4096,
        cores: 4,
        width: 1280,
        height: 2856,
        density: 495,
        keyboard: false,
        sd_card: false,
        orientation: "portrait",
        gpu_mode: "host",
      },
      vm_heap_mb: 256,
      skin_name: "1280x2856",
      effective: { ram_mb: 4096, vm_heap_mb: 256, cores: 4, adjustments: [] },
      lock: { locked: true, pid: 4242, detail: "The emulator runs this AVD." },
    }),
    device_hardware_limits: () => ({
      ram_min_mb: 2048,
      ram_max_mb: 16384,
      cores_min: 1,
      cores_max: 12,
      vm_heap_min_mb: 64,
      vm_heap_max_mb: 576,
      lcd_min_px: 320,
      lcd_max_px: 4096,
      density_min: 120,
      density_max: 640,
      gpu_modes: ["auto", "host", "swiftshader_indirect"],
      disk_min_bytes: 2_147_483_648,
      disk_alignment_bytes: 1_048_576,
    }),
    plan_media_import: (args) => ({
      items: ((args?.paths as string[]) ?? []).map((path) => ({
        path,
        name: path.split("/").at(-1),
        kind: /\.(jpe?g|png|heic)$/i.test(path) ? "image" : "other",
        remote: `/sdcard/Pictures/${path.split("/").at(-1)}`,
      })),
      skipped: [],
    }),
    import_media: () => [],
  };
}
