/**
 * Which devices to capture, and how, from what is on screen.
 *
 * Only pictures someone can see are captured: the open device at the focus
 * rate, or the tiles in front on the fleet stage at the tile rate. Nothing
 * while the window is hidden, another tab is open, or a screen covers the
 * device.
 */

import type { DisplaySize } from "@/types/stream";

/** One stream the fleet should run. */
export interface StreamWant {
  deviceId: string;
  fps: number;
  /** The largest picture the view shows, or `null` for full size. */
  display: DisplaySize | null;
}

/**
 * The rate asked for on the open device. The emulator's gRPC service meets
 * it while the screen moves; the adb fallback backs off to what it can do.
 */
export const FOCUS_FPS = 30;

/**
 * The box the open device's frames are reduced to, in device pixels: about
 * the size the screen is drawn at, so a full-size frame does not cross to the
 * webview 30 times a second.
 */
export const FOCUS_DISPLAY: DisplaySize = { width: 1280, height: 1280 };

/**
 * The box a tile frame is reduced to, in device pixels. A slab on the stage
 * shows its glass at a few hundred pixels.
 */
export const TILE_DISPLAY: DisplaySize = { width: 640, height: 640 };

/** How many slabs on each side of the front one show their screen. */
const NEIGHBOURS = 1;

/** The most devices the wall captures at once, in fleet order. */
export const MAX_WALL_STREAMS = 12;

/** Statuses whose screen can be captured. */
export function capturable(status: string): boolean {
  return status === "running" || status === "not_responding";
}

export interface StreamScene {
  windowVisible: boolean;
  tab: string;
  /** The fleet tab's stack, root excluded. */
  fleetStack: readonly {
    screen: string;
    params: Readonly<Record<string, string>>;
  }[];
  devices: readonly { id: string; status: string }[];
  selectedId: string | null;
  tileFps: number;
}

/** The wall's streams: the first devices that can be captured, at the tile rate. */
export function wallStreams(
  devices: readonly { id: string; status: string }[],
  tileFps: number,
): StreamWant[] {
  return devices
    .filter((device) => capturable(device.status))
    .slice(0, MAX_WALL_STREAMS)
    .map((device) => ({
      deviceId: device.id,
      fps: tileFps,
      display: TILE_DISPLAY,
    }));
}

/** One device held open: its stream at the focus rate, if it can be captured. */
export function focusStreams(
  device: { id: string; status: string } | null | undefined,
): StreamWant[] {
  return device && capturable(device.status)
    ? [{ deviceId: device.id, fps: FOCUS_FPS, display: FOCUS_DISPLAY }]
    : [];
}

export function plannedStreams(scene: StreamScene): StreamWant[] {
  if (!scene.windowVisible || scene.tab !== "fleet") return [];
  const top = scene.fleetStack.at(-1);
  if (top?.screen === "wall") return wallStreams(scene.devices, scene.tileFps);
  if (top) {
    if (top.screen !== "device") return [];
    return focusStreams(scene.devices.find((d) => d.id === top.params.id));
  }
  const front = Math.max(
    0,
    scene.devices.findIndex((device) => device.id === scene.selectedId),
  );
  return scene.devices
    .filter(
      (device, index) =>
        Math.abs(index - front) <= NEIGHBOURS && capturable(device.status),
    )
    .map((device) => ({
      deviceId: device.id,
      fps: scene.tileFps,
      display: TILE_DISPLAY,
    }));
}

/** Two wants that need the same stream: a rate change alone does not restart it. */
export function sameDisplay(
  a: DisplaySize | null,
  b: DisplaySize | null,
): boolean {
  return a?.width === b?.width && a?.height === b?.height;
}
