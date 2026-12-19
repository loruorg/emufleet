"use client";

import { invoke } from "@tauri-apps/api/core";
import { LogicalSize } from "@tauri-apps/api/dpi";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { currentMonitor } from "@tauri-apps/api/window";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { useWindowDrop } from "@/components/extras/media-drop";
import { barrierMask, barrierScore } from "@/components/fleet-strip/barriers";
import { MacroMenu } from "@/components/macros/menu";
import { DeviceKeys } from "@/components/phone/device-keys";
import { LiveDevice } from "@/components/phone/live-device";
import { PowerButton } from "@/components/phone/power-button";
import { StatusDot } from "@/components/phone/status-dot";
import {
  LeaveFullScreen,
  useWindowPrefs,
  WindowControls,
} from "@/components/windows/window-controls";
import { focusStreams } from "@/hooks/stream-plan";
import { useStreams, useTileStream } from "@/hooks/use-device-stream";
import {
  refreshFleet,
  useBootReport,
  useDevice,
  useFleetLoading,
  useFleetSync,
} from "@/hooks/use-devices";
import { useDeviceActions, useDevicePresets } from "@/hooks/use-fleet";
import { usePaused } from "@/hooks/use-paused";
import { usePlatformMark } from "@/hooks/use-platform-mark";
import { useWindowVisible } from "@/hooks/use-window-visible";
import { shownStatus } from "@/lib/paused";
import type { Device } from "@/types/device";

/** What this window shows, from `device_window_target`. */
interface DeviceWindowTarget {
  deviceId: string;
  /** Start the device if it is stopped: the window was opened to launch it. */
  start: boolean;
}

/** Sent by the backend when an open device window is asked to start. */
const START_EVENT = "device-window-start";

/**
 * Room around the screen, in logical pixels: the top bar, the caption, the
 * keys and the frame. The same as `CHROME_*` in `src-tauri/src/windows`.
 */
const CHROME_WIDTH = 48;
const CHROME_HEIGHT = 164;

/** A turned window takes at most this share of the display. */
const MAX_DISPLAY_SHARE = 0.9;

/**
 * Asked one time for the life of the page: the backend gives the start
 * request to the first ask only, and a second effect run must not lose it.
 */
let targetOnce: Promise<DeviceWindowTarget> | null = null;
function readTarget(): Promise<DeviceWindowTarget> {
  targetOnce ??= invoke<DeviceWindowTarget>("device_window_target");
  return targetOnce;
}

/**
 * One device in its own window: its live screen, its keys, and Start or
 * Stop. The screen fills the window height and keeps its shape when the
 * window changes size.
 */
export function DeviceWindow() {
  usePlatformMark();
  useFleetSync();
  const [target, setTarget] = useState<DeviceWindowTarget | null>(null);

  useEffect(() => {
    let live = true;
    void readTarget()
      .then((next) => {
        if (live) setTarget(next);
      })
      .catch((error: unknown) => console.error(error));
    return () => {
      live = false;
    };
  }, []);

  return (
    <div className="bg-ground text-ink flex h-dvh w-full flex-col overflow-hidden">
      {target ? (
        <Held deviceId={target.deviceId} start={target.start} />
      ) : (
        <div data-tauri-drag-region className="phone-status shrink-0" />
      )}
    </div>
  );
}

function Held({ deviceId, start }: { deviceId: string; start: boolean }) {
  const { t } = useTranslation();
  const device = useDevice(deviceId);
  const loading = useFleetLoading();
  const event = useBootReport(deviceId);
  const presets = useDevicePresets();
  const actions = useDeviceActions(refreshFleet);
  const visible = useWindowVisible();
  const paused = usePaused(deviceId);
  const windowPrefs = useWindowPrefs();
  useWindowDrop(device);

  useStreams(visible ? focusStreams(device) : [], device ? [device] : []);
  useStartRequests(device, deviceId, start, actions.start);
  useTurnWindow(deviceId);

  const name = device?.display_name;
  useEffect(() => {
    if (name) void getCurrentWebviewWindow().setTitle(name);
  }, [name]);

  if (!device) {
    return (
      <>
        <div data-tauri-drag-region className="phone-status shrink-0" />
        {loading ? null : (
          <div className="px-5 py-6">
            <h1 className="text-ink text-base">{t("phone.device.gone")}</h1>
            <p className="text-muted mt-1 text-sm">
              {t("phone.device.goneBody")}
            </p>
          </div>
        )}
      </>
    );
  }

  const status = shownStatus(device.status, paused);
  const passed = barrierScore(event, device.status);
  const live = (
    <LiveDevice
      device={device}
      preset={presets[device.preset_id]}
      ladder={barrierMask(event, device.status)}
      busy={actions.busy.has(device.id)}
      onStart={() => void actions.start(device)}
      fill
    />
  );

  if (windowPrefs.prefs.fullScreen) {
    // The phone on black, at its own shape. Esc, F11 or the corner button
    // leave.
    return (
      <main className="relative flex min-h-0 flex-1 flex-col bg-(--black) pt-3">
        <LeaveFullScreen onLeave={() => windowPrefs.setFullScreen(false)} />
        {live}
      </main>
    );
  }

  return (
    <>
      <div
        data-tauri-drag-region
        className="phone-status flex shrink-0 items-center gap-2"
      >
        <StatusDot status={status} progress={passed / 4} size={10} />
        <span
          data-tauri-drag-region
          className="text-ink min-w-0 truncate text-sm"
        >
          {device.display_name}
        </span>
        <span
          data-tauri-drag-region
          className="text-muted flex-1 shrink-0 text-xs whitespace-nowrap"
        >
          {status === "booting"
            ? t("phone.fleet.booting", { passed })
            : t(`common.status.${status}`)}
        </span>
        <MacroMenu device={device} />
        <WindowControls
          prefs={windowPrefs.prefs}
          onPin={windowPrefs.setPinned}
          onFullScreen={windowPrefs.setFullScreen}
        />
        <PowerButton device={device} actions={actions} />
      </div>
      <main className="flex min-h-0 flex-1 flex-col">
        {live}
        <DeviceKeys
          device={device}
          onShot={() => void actions.screenshot(device)}
          className="mx-auto mt-2 mb-3 w-[calc(100%-2rem)] max-w-[24rem] shrink-0"
        />
      </main>
    </>
  );
}

/**
 * Turn the window with the screen. The long side of the screen keeps its
 * length, so a device turned to landscape does not shrink to the width of a
 * portrait window. The window stays inside the display.
 */
function useTurnWindow(deviceId: string) {
  const { width, height } = useTileStream(deviceId);
  const landscape = width > 0 && height > 0 ? width > height : null;
  const last = useRef<boolean | null>(null);

  useEffect(() => {
    if (landscape === null) return;
    const before = last.current;
    last.current = landscape;
    if (before === null || before === landscape) return;
    const ratio = width / height;
    const current = getCurrentWebviewWindow();
    void (async () => {
      const scale = await current.scaleFactor();
      const size = (await current.innerSize()).toLogical(scale);
      const long = Math.max(
        size.width - CHROME_WIDTH,
        size.height - CHROME_HEIGHT,
      );
      let screen = landscape
        ? { width: long, height: long / ratio }
        : { width: long * ratio, height: long };
      const monitor = await currentMonitor();
      if (monitor) {
        const room = monitor.size.toLogical(monitor.scaleFactor);
        const fit = Math.min(
          1,
          (room.width * MAX_DISPLAY_SHARE - CHROME_WIDTH) / screen.width,
          (room.height * MAX_DISPLAY_SHARE - CHROME_HEIGHT) / screen.height,
        );
        screen = { width: screen.width * fit, height: screen.height * fit };
      }
      await current.setSize(
        new LogicalSize(
          Math.round(screen.width + CHROME_WIDTH),
          Math.round(screen.height + CHROME_HEIGHT),
        ),
      );
    })().catch((error: unknown) => console.warn("turn window", error));
  }, [landscape, width, height]);
}

/**
 * Start the device when the window was opened to launch it, or is asked to
 * later. A request is used up when the device starts, or when it is seen
 * live, so a device the user stops here does not start again by itself.
 */
function useStartRequests(
  device: Device | null,
  deviceId: string,
  start: boolean,
  run: (device: Device) => Promise<void>,
) {
  const wanted = useRef(start);
  const [asks, setAsks] = useState(0);

  useEffect(() => {
    const unlisten = getCurrentWebviewWindow().listen<string>(
      START_EVENT,
      (event) => {
        if (event.payload !== deviceId) return;
        wanted.current = true;
        setAsks((count) => count + 1);
      },
    );
    return () => {
      void unlisten.then((stop) => stop());
    };
  }, [deviceId]);

  const status = device?.status;
  // biome-ignore lint/correctness/useExhaustiveDependencies: `asks` re-runs the check after a new request; `device` is read when the status says so.
  useEffect(() => {
    if (!wanted.current || !device) return;
    if (status === "stopped" || status === "error") {
      wanted.current = false;
      void run(device);
    } else if (
      status === "running" ||
      status === "booting" ||
      status === "not_responding"
    ) {
      wanted.current = false;
    }
  }, [status, asks, run]);
}
