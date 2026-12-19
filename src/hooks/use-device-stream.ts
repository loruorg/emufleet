"use client";

import { Channel, invoke } from "@tauri-apps/api/core";
import {
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";

import { useShell } from "@/components/shell/shell-context";
import {
  capturable,
  plannedStreams,
  type StreamWant,
  sameDisplay,
} from "@/hooks/stream-plan";
import { useAppSettings } from "@/hooks/use-settings";
import { useWindowVisible } from "@/hooks/use-window-visible";
import type { Device } from "@/types/device";
import {
  type FrameMessage,
  parseFrame,
  type StreamNotice,
} from "@/types/stream";

/**
 * The live-frame plumbing.
 *
 * **One channel per stream.** Each `start_device_stream` gets a new Tauri
 * channel, and frames arrive on it as raw bytes. A message from a channel
 * that is no longer the device's current one is dropped, so a restarted
 * stream (which counts its frames from 1 again) is never hidden behind the
 * last frame of the old one.
 *
 * **Two kinds of state.** What a view shows around the picture (size, problem,
 * whether a picture exists) changes rarely and drives React. The picture
 * itself changes with every frame and is handed to subscribers that draw it,
 * so a frame does not re-render the screen.
 *
 * **A frame with no pixels is still news.** The backend sends no pixels when
 * the screen has not changed; the message still says the stream is live, so
 * the picture is not marked stale.
 */

/** What a view knows about a device's stream. */
export interface TileStream {
  /** The device's screen size from the last frame, rotated as the device is. 0 before one. */
  width: number;
  height: number;
  /** True once a picture has arrived since the device last started. */
  hasPicture: boolean;
  /** The last capture failure, kept until a frame succeeds. */
  problem: string | null;
  /** True while a stream for the device runs. */
  streaming: boolean;
}

/** The latest picture of a device's screen. */
export interface Picture {
  bitmap: ImageBitmap;
  seq: number;
}

const NO_STREAM: TileStream = {
  width: 0,
  height: 0,
  hasPicture: false,
  problem: null,
  streaming: false,
};

/** A picture with no frame or live message for this long is stale. */
const STALE_FLOOR_MS = 4000;
/** Wait this long before asking a device that refused a stream again. */
const RETRY_MS = 6000;

/* -------------------------------------------------------------------------
 * The store
 * ---------------------------------------------------------------------- */

const meta = new Map<string, TileStream>();
const pictures = new Map<string, Picture>();
/** When the last frame message, with or without pixels, landed. */
const heard = new Map<string, number>();
const metaListeners = new Map<string, Set<() => void>>();
const pictureListeners = new Map<string, Set<(picture: Picture) => void>>();

function readMeta(deviceId: string): TileStream {
  return meta.get(deviceId) ?? NO_STREAM;
}

function patchMeta(deviceId: string, next: Partial<TileStream>) {
  const current = readMeta(deviceId);
  const merged = { ...current, ...next };
  const changed = (Object.keys(merged) as (keyof TileStream)[]).some(
    (key) => merged[key] !== current[key],
  );
  if (!changed) return;
  meta.set(deviceId, merged);
  for (const listener of metaListeners.get(deviceId) ?? []) listener();
}

function listenTo<T>(map: Map<string, Set<T>>, deviceId: string, listener: T) {
  let set = map.get(deviceId);
  if (!set) {
    set = new Set();
    map.set(deviceId, set);
  }
  set.add(listener);
  return () => {
    set?.delete(listener);
    if (set?.size === 0) map.delete(deviceId);
  };
}

/** One device's stream state. Re-renders only when it changes, not per frame. */
export function useTileStream(deviceId: string): TileStream {
  const subscribe = useCallback(
    (listener: () => void) => listenTo(metaListeners, deviceId, listener),
    [deviceId],
  );
  const snapshot = useCallback(() => readMeta(deviceId), [deviceId]);
  return useSyncExternalStore(subscribe, snapshot, () => NO_STREAM);
}

/** Call `draw` with each new picture of a device, and once with the current one. */
export function subscribePicture(
  deviceId: string,
  draw: (picture: Picture) => void,
): () => void {
  const current = pictures.get(deviceId);
  if (current) draw(current);
  return listenTo(pictureListeners, deviceId, draw);
}

/**
 * The latest picture as React state, for a view that renders per frame.
 * `null` once the device stops, so a restart never shows the run before.
 */
export function usePicture(deviceId: string): Picture | null {
  const { hasPicture } = useTileStream(deviceId);
  const [picture, setPicture] = useState<Picture | null>(
    () => pictures.get(deviceId) ?? null,
  );
  useEffect(() => {
    setPicture(pictures.get(deviceId) ?? null);
    return subscribePicture(deviceId, setPicture);
  }, [deviceId]);
  return hasPicture ? picture : null;
}

/**
 * True when the picture on screen may no longer be current: a capture failed,
 * or nothing arrived for longer than a few frame intervals.
 */
export function useStale(deviceId: string): boolean {
  const [stale, setStale] = useState(false);
  useEffect(() => {
    const check = () => {
      const run = runs.get(deviceId);
      const state = readMeta(deviceId);
      if (!run || !state.hasPicture) {
        setStale(false);
        return;
      }
      const limit = Math.max(STALE_FLOOR_MS, 3000 / run.fps);
      const quiet = Date.now() - (heard.get(deviceId) ?? 0) > limit;
      setStale(state.problem !== null || quiet);
    };
    check();
    const timer = window.setInterval(check, 1000);
    const unsubscribe = listenTo(metaListeners, deviceId, check);
    return () => {
      window.clearInterval(timer);
      unsubscribe();
    };
  }, [deviceId]);
  return stale;
}

/** Drop what is known about a device's screen, for a device that stopped. */
function forgetScreen(deviceId: string) {
  pictures.delete(deviceId);
  heard.delete(deviceId);
  patchMeta(deviceId, NO_STREAM);
}

/* -------------------------------------------------------------------------
 * Frames in
 * ---------------------------------------------------------------------- */

/** One running stream, as this window started it. */
interface Run {
  channel: Channel<ArrayBuffer | StreamNotice>;
  fps: number;
  display: StreamWant["display"];
  /** The highest sequence number read, and the highest one drawn. */
  seq: number;
  drawn: number;
}

const runs = new Map<string, Run>();

function decode(frame: FrameMessage): Promise<ImageBitmap> {
  if (frame.pixels === "png") {
    return createImageBitmap(new Blob([frame.body], { type: "image/png" }));
  }
  const pixels = new Uint8ClampedArray(
    frame.body.buffer,
    frame.body.byteOffset,
    frame.body.byteLength,
  );
  return createImageBitmap(new ImageData(pixels, frame.width, frame.height));
}

function receive(
  deviceId: string,
  run: Run,
  message: ArrayBuffer | StreamNotice,
) {
  if (runs.get(deviceId) !== run) return;
  if (message instanceof ArrayBuffer) {
    const frame = parseFrame(message);
    if (!frame || frame.seq <= run.seq) return;
    run.seq = frame.seq;
    heard.set(deviceId, Date.now());
    patchMeta(deviceId, {
      width: frame.sourceWidth,
      height: frame.sourceHeight,
      problem: null,
      streaming: true,
    });
    if (frame.pixels === "unchanged") return;
    void decode(frame)
      .then((bitmap) => {
        if (runs.get(deviceId) !== run || frame.seq <= run.drawn) return;
        run.drawn = frame.seq;
        const picture = { bitmap, seq: frame.seq };
        pictures.set(deviceId, picture);
        patchMeta(deviceId, { hasPicture: true });
        for (const draw of pictureListeners.get(deviceId) ?? []) draw(picture);
      })
      .catch(() => {
        /* A frame the webview cannot decode is skipped; the next one replaces it. */
      });
    return;
  }
  if (message.kind === "problem") {
    patchMeta(deviceId, { problem: message.message });
    return;
  }
  // The backend ended the stream because the device is no longer active.
  // The device list may not say so yet, so wait before asking again.
  runs.delete(deviceId);
  patchMeta(deviceId, { streaming: false, problem: message.detail });
  holdOff(deviceId);
}

/* -------------------------------------------------------------------------
 * Lifecycle
 * ---------------------------------------------------------------------- */

/**
 * A window that loads cannot read the channels of streams it opened before
 * it loaded, so its streams are stopped one time, before it starts new ones.
 * Other windows keep theirs.
 */
let cleared: Promise<unknown> | null = null;
function clearOnce(): Promise<unknown> {
  cleared ??= invoke("stop_all_device_streams").catch(() => {});
  return cleared;
}

/** Devices that refused a stream, and when to ask again. */
const refusedUntil = new Map<string, number>();
const reconcileListeners = new Set<() => void>();
function wakeReconcile() {
  for (const listener of reconcileListeners) listener();
}

/** Do not start a stream for this device again until {@link RETRY_MS} has passed. */
function holdOff(deviceId: string) {
  refusedUntil.set(deviceId, Date.now() + RETRY_MS);
  window.setTimeout(wakeReconcile, RETRY_MS);
}

function startStream(want: StreamWant) {
  const channel = new Channel<ArrayBuffer | StreamNotice>();
  const run: Run = {
    channel,
    fps: want.fps,
    display: want.display,
    seq: 0,
    drawn: 0,
  };
  channel.onmessage = (message) => receive(want.deviceId, run, message);
  runs.set(want.deviceId, run);
  patchMeta(want.deviceId, { streaming: true });
  void clearOnce()
    .then(() =>
      invoke("start_device_stream", {
        deviceId: want.deviceId,
        fps: want.fps,
        display: want.display,
        channel,
      }),
    )
    .catch((error: unknown) => {
      if (runs.get(want.deviceId) !== run) return;
      runs.delete(want.deviceId);
      patchMeta(want.deviceId, { streaming: false, problem: String(error) });
      holdOff(want.deviceId);
    });
}

function stopStream(deviceId: string) {
  if (!runs.delete(deviceId)) return;
  patchMeta(deviceId, { streaming: false });
  void invoke("stop_device_stream", { deviceId }).catch(() => {
    /* It ended on its own between the check and the call. */
  });
}

/**
 * Keep the main window's streams matched to what is on screen.
 *
 * Captures only what someone can see ({@link plannedStreams}): the open
 * device, or the slabs in front on the fleet stage. A hidden window, another
 * tab or a screen pushed over the device stops them. The tile rate is the
 * "Tile frame rate" preference, and a change to it retunes the running
 * streams at once.
 */
export function useFleetStreams(devices: Device[], selectedId: string | null) {
  const { tab, stacks } = useShell();
  const { tileFps } = useAppSettings();
  const windowVisible = useWindowVisible();
  useStreams(
    plannedStreams({
      windowVisible,
      tab,
      fleetStack: stacks.fleet,
      devices,
      selectedId,
      tileFps,
    }),
    devices,
  );
}

/**
 * Keep this window's streams matched to `wants`: start what is wanted, stop
 * what is not, and retune a rate that changed. Each window has its own
 * streams, so a device window and the main window can show the same device.
 */
export function useStreams(
  wants: StreamWant[],
  devices: readonly Pick<Device, "id" | "status">[],
) {
  const [wakes, setWakes] = useState(0);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    const wake = () => {
      if (mounted.current) setWakes((count) => count + 1);
    };
    reconcileListeners.add(wake);
    return () => {
      mounted.current = false;
      reconcileListeners.delete(wake);
      runs.clear();
      // A later start waits for this stop, so the stop cannot land after it.
      cleared = invoke("stop_all_device_streams").catch(() => {});
    };
  }, []);

  const key = JSON.stringify(wants);
  // Devices whose screen cannot be captured lose their picture, so a restart
  // never shows the last frame of the run before.
  const idle = devices
    .filter((device) => !capturable(device.status))
    .map((device) => device.id)
    .join(",");

  // biome-ignore lint/correctness/useExhaustiveDependencies: `wakes` re-runs the reconcile after a refusal or an unasked stop.
  useEffect(() => {
    const wanted: StreamWant[] = JSON.parse(key);
    const ids = new Set(wanted.map((want) => want.deviceId));
    for (const id of [...runs.keys()]) if (!ids.has(id)) stopStream(id);
    for (const want of wanted) {
      const run = runs.get(want.deviceId);
      if (run && sameDisplay(run.display, want.display)) {
        if (run.fps !== want.fps) {
          run.fps = want.fps;
          void invoke("set_stream_rate", {
            deviceId: want.deviceId,
            fps: want.fps,
          }).catch(() => {});
        }
        continue;
      }
      if ((refusedUntil.get(want.deviceId) ?? 0) > Date.now()) continue;
      startStream(want);
    }
  }, [key, wakes]);

  useEffect(() => {
    for (const id of idle.split(",").filter(Boolean)) {
      refusedUntil.delete(id);
      if (!runs.has(id)) forgetScreen(id);
    }
  }, [idle]);
}
