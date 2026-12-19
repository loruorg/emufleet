"use client";

/**
 * Live device state for the inspector: battery, network, cellular, sensors
 * and location.
 *
 * # Why a store and not five `useEffect`s
 *
 * An inspector section renders its `summary` whether it is open or closed and
 * its body only while open, so two components want the same reading at once.
 * Each channel below is one shared subscription per device: the first
 * subscriber starts the poll, the last one to leave stops it, and both halves
 * read the identical object. Nothing polls a device that is not running, and
 * nothing polls a channel nobody is looking at.
 *
 * # Four states, always
 *
 * {@link Async} carries all four — `idle` (nothing attempted, because the
 * device is not up), `loading`, `ready` and `error` — and keeps the last good
 * `value` through a reload, so a refreshing panel never blinks back to empty.
 * The old surfaces destructured the value and dropped the flags, which is how
 * a cold start rendered a confident, wrong "nothing here".
 */

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";

import {
  type Async,
  type Channel,
  createChannel,
  errorText,
  idle,
} from "@/hooks/device-channel";
import { EMPTY_TRACE, nextTrace, type RouteTrace } from "@/hooks/route-trace";
import { invokeList } from "@/lib/ipc";
import type { Device } from "@/types/device";
import {
  EVENT_ROUTE_PROGRESS,
  type LastFix,
  type RoutePreview,
  type RouteProgress,
  type RouteStatus,
} from "@/types/geo";
import type {
  DeviceSensors,
  FingerState,
  PostureState,
  RotationState,
} from "@/types/sensors";
import type {
  BatteryState,
  NetworkProfileInfo,
  NetworkState,
  RadioState,
} from "@/types/state";

export type { Async, Channel, Phase } from "@/hooks/device-channel";
export { errorText };

/**
 * Bind a channel to a component.
 *
 * The only hook-bearing part of the store, so the rules of hooks are checkable
 * by reading this one function. `enabled` is the gate: a device that is not
 * running is never polled, and turning the gate off marks the channel idle
 * rather than leaving a stale reading looking live.
 */
function useChannel<T>(
  channel: Channel<T>,
  deviceId: string | null,
  enabled: boolean,
): Async<T> {
  const subscribe = useCallback(
    (notify: () => void) =>
      deviceId ? channel.subscribe(deviceId, notify) : () => undefined,
    [channel, deviceId],
  );

  const snapshot = useCallback(
    () => (deviceId ? channel.snapshot(deviceId) : idle<T>()),
    [channel, deviceId],
  );

  const state = useSyncExternalStore(subscribe, snapshot, () => idle<T>());

  useEffect(() => {
    if (deviceId) channel.arm(deviceId, enabled);
  }, [channel, deviceId, enabled]);

  return state;
}

/* -------------------------------------------------------------------------
 * The five channels
 * ---------------------------------------------------------------------- */

/** `power display` reads back completely, so this is the device's own answer. */
export const batteryChannel = createChannel<BatteryState>(
  (deviceId) => invoke<BatteryState>("get_battery", { deviceId }),
  6000,
);

/** `network status` reads back both rates and both latencies. */
export const networkChannel = createChannel<NetworkState>(
  (deviceId) => invoke<NetworkState>("get_network_state", { deviceId }),
  8000,
);

/**
 * `gsm status` reports registration and nothing else, so `RadioState.requested`
 * is a record of intent rather than a reading. The UI marks the difference.
 */
export const cellularChannel = createChannel<RadioState>(
  (deviceId) => invoke<RadioState>("get_cellular_state", { deviceId }),
  10000,
);

/**
 * Enumerated per device, never hard-coded: which sensors exist depends on the
 * AVD's `config.ini` and the emulator build. One read, then on demand — the
 * whole list is a `sensor status` plus a `get` per sensor.
 */
export const sensorChannel = createChannel<DeviceSensors>(
  (deviceId) => invoke<DeviceSensors>("list_sensors", { deviceId }),
  0,
);

/**
 * The last fix EmuFleet sent, not a reading: the console has no verb that
 * reports a position. `null` before the first fix of a session.
 */
export const locationChannel = createChannel<LastFix | null>(
  (deviceId) => invoke<LastFix | null>("get_location", { deviceId }),
  5000,
);

/** Route playback state. Events carry the ticks; this catches state changes. */
export const routeChannel = createChannel<RouteStatus | null>(
  (deviceId) => invoke<RouteStatus | null>("route_status", { deviceId }),
  4000,
);

/* -------------------------------------------------------------------------
 * Hooks
 * ---------------------------------------------------------------------- */

/** Whether a device can answer a console command at all. */
export function isReachable(device: Device | null): boolean {
  return device !== null && device.status === "running" && device.port > 0;
}

export function useBattery(device: Device | null): Async<BatteryState> {
  return useChannel(batteryChannel, device?.id ?? null, isReachable(device));
}

export function useNetwork(device: Device | null): Async<NetworkState> {
  return useChannel(networkChannel, device?.id ?? null, isReachable(device));
}

export function useCellular(device: Device | null): Async<RadioState> {
  return useChannel(cellularChannel, device?.id ?? null, isReachable(device));
}

export function useSensors(device: Device | null): Async<DeviceSensors> {
  return useChannel(sensorChannel, device?.id ?? null, isReachable(device));
}

export function useLocation(device: Device | null): Async<LastFix | null> {
  return useChannel(locationChannel, device?.id ?? null, isReachable(device));
}

/**
 * The emulator's own link profiles.
 *
 * Host-side and device-independent, so it is read once for the whole session
 * rather than per device. Named profiles carry real figures and the
 * `-netspeed`/`-netdelay` pair that applies them from the first packet.
 */
let profileCache: NetworkProfileInfo[] | null = null;

export function useNetworkProfiles(): Async<NetworkProfileInfo[]> {
  const [state, setState] = useState<Async<NetworkProfileInfo[]>>(() =>
    profileCache
      ? { phase: "ready", value: profileCache, error: null, seq: 1 }
      : idle<NetworkProfileInfo[]>(),
  );

  useEffect(() => {
    if (profileCache) return;
    let live = true;
    setState((prev) => ({ ...prev, phase: "loading", error: null }));
    invokeList<NetworkProfileInfo>("list_network_profiles")
      .then((value) => {
        profileCache = value;
        if (live) setState({ phase: "ready", value, error: null, seq: 1 });
      })
      .catch((error: unknown) => {
        if (live) {
          setState({
            phase: "error",
            value: null,
            error: errorText(error),
            seq: 0,
          });
        }
      });
    return () => {
      live = false;
    };
  }, []);

  return state;
}

/* -------------------------------------------------------------------------
 * Route playback
 * ---------------------------------------------------------------------- */

/**
 * The live track of each device, kept for the whole session.
 *
 * Module level, not component state, so a screen that closes and opens again
 * shows the track it had. One event listener feeds every device from the
 * first route screen until the app closes, so no tick is lost while no screen
 * shows the device.
 */
const traces = new Map<string, RouteTrace>();
const traceListeners = new Map<string, Set<() => void>>();
let traceSource: Promise<unknown> | null = null;

function listenForTraces() {
  if (traceSource) return;
  traceSource = listen<RouteProgress>(EVENT_ROUTE_PROGRESS, (event) => {
    const progress = event.payload;
    const id = progress.deviceId;
    traces.set(
      id,
      nextTrace(traces.get(id) ?? EMPTY_TRACE, progress, Date.now()),
    );
    const listeners = traceListeners.get(id);
    for (const notify of listeners ?? []) notify();
    // The status carries the index and the state. Read it again only while
    // a screen shows this device.
    if (listeners?.size) void routeChannel.refresh(id);
  });
}

function subscribeTrace(deviceId: string, notify: () => void): () => void {
  listenForTraces();
  let listeners = traceListeners.get(deviceId);
  if (!listeners) {
    listeners = new Set();
    traceListeners.set(deviceId, listeners);
  }
  listeners.add(notify);
  return () => {
    listeners.delete(notify);
  };
}

/**
 * Each device's route path for the map, made short by the backend. Read once
 * for each loaded route (its `route.id`), not on each status poll.
 */
const previews = new Map<string, RoutePreview>();

function useRoutePreview(
  deviceId: string | null,
  routeId: number | null,
): RoutePreview | null {
  const [, setVersion] = useState(0);

  useEffect(() => {
    if (!deviceId || routeId === null) return;
    if (previews.get(deviceId)?.routeId === routeId) return;
    let live = true;
    invoke<RoutePreview | null>("route_preview", { deviceId })
      .then((preview) => {
        if (preview) previews.set(deviceId, preview);
        if (live) setVersion((n) => n + 1);
      })
      // A missing preview only removes the faint line; the route still plays.
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [deviceId, routeId]);

  const preview = deviceId ? previews.get(deviceId) : undefined;
  return preview && preview.routeId === routeId ? preview : null;
}

export interface RoutePlayback {
  status: Async<RouteStatus | null>;
  /** The live track of the loaded route. Empty for any other route. */
  trace: RouteTrace;
  /** The loaded route's path, made short, or null until it arrives. */
  preview: RoutePreview | null;
  refresh: () => Promise<void>;
}

/**
 * Route status, the live track and the route's path.
 *
 * The track is built from the fixes the device was actually sent, so it shows
 * where the device has been. The preview shows where the file says it goes.
 */
export function useRoutePlayback(device: Device | null): RoutePlayback {
  const deviceId = device?.id ?? null;
  const status = useChannel(routeChannel, deviceId, isReachable(device));

  const subscribe = useCallback(
    (notify: () => void) =>
      deviceId ? subscribeTrace(deviceId, notify) : () => undefined,
    [deviceId],
  );
  const snapshot = useCallback(
    () => (deviceId ? traces.get(deviceId) : undefined) ?? EMPTY_TRACE,
    [deviceId],
  );
  const stored = useSyncExternalStore(subscribe, snapshot, () => EMPTY_TRACE);

  const routeId = status.value?.route.id ?? null;
  const trace = stored.routeId === routeId ? stored : EMPTY_TRACE;
  const preview = useRoutePreview(deviceId, routeId);

  const refresh = useCallback(async () => {
    if (deviceId) await routeChannel.refresh(deviceId);
  }, [deviceId]);

  return { status, trace, preview, refresh };
}

/* -------------------------------------------------------------------------
 * Writing
 * ---------------------------------------------------------------------- */

export interface Writer {
  /** True while a write is in flight. Bind it to the control's disabled. */
  busy: boolean;
  /** The last write failure, or null. Show it; do not log it. */
  error: string | null;
  clear: () => void;
  /**
   * Run a write and publish its read-back into `channel`.
   *
   * Every setter in this backend ends by reading the device, so the value
   * that comes back is what the device took, not what was asked for.
   */
  run: <T>(
    channel: Pick<Channel<T>, "put">,
    deviceId: string,
    call: () => Promise<T>,
  ) => Promise<T | null>;
}

export function useWriter(): Writer {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const live = useRef(true);

  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);

  const run = useCallback(
    async <T>(
      channel: Pick<Channel<T>, "put">,
      deviceId: string,
      call: () => Promise<T>,
    ): Promise<T | null> => {
      setBusy(true);
      setError(null);
      try {
        const value = await call();
        channel.put(deviceId, value);
        return value;
      } catch (failure) {
        if (live.current) setError(errorText(failure));
        return null;
      } finally {
        if (live.current) setBusy(false);
      }
    },
    [],
  );

  return { busy, error, clear: () => setError(null), run };
}

/* -------------------------------------------------------------------------
 * Rotation, posture and the finger
 * ---------------------------------------------------------------------- */

/**
 * Where the device faces and what its screen shows. Every turn replies with
 * this shape, so a write puts its reply here and the panel reads it again
 * when it opens.
 */
export const rotationChannel = createChannel<RotationState>(
  (deviceId) => invoke<RotationState>("get_rotation", { deviceId }),
  0,
);

/** A foldable's hinge angles and the posture they make. */
export const postureChannel = createChannel<PostureState>(
  (deviceId) => invoke<PostureState>("get_posture", { deviceId }),
  0,
);

const LIFTED: FingerState = { state: "lifted" };

/**
 * The finger on the reader, as EmuFleet last sent it.
 *
 * The console has no verb that reads the finger. A device starts with nothing
 * on the reader, so a fresh read is "lifted", and each touch and lift puts
 * what it sent. The UI says that this is a record, not a reading.
 */
export const fingerChannel = createChannel<FingerState>(
  () => Promise.resolve(LIFTED),
  0,
);

export function useRotation(device: Device | null): Async<RotationState> {
  return useChannel(rotationChannel, device?.id ?? null, isReachable(device));
}

/** A device that cannot fold subscribes to nothing. */
export function usePosture(
  device: Device | null,
  foldable: boolean,
): Async<PostureState> {
  return useChannel(
    postureChannel,
    foldable ? (device?.id ?? null) : null,
    isReachable(device),
  );
}

export function useFinger(device: Device | null): Async<FingerState> {
  return useChannel(fingerChannel, device?.id ?? null, isReachable(device));
}
