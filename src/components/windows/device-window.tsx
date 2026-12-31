"use client";

import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import {
  type CSSProperties,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { useTranslation } from "react-i18next";

import { useDeviceKeys } from "@/components/device-strip/keys";
import { foldKeys } from "@/components/device-strip/model";
import { DeviceStrip, StripButton } from "@/components/device-strip/strip";
import { useWindowDrop } from "@/components/extras/media-drop";
import { barrierMask } from "@/components/fleet-strip/barriers";
import { Close, ExitFullScreen, Minimize, More } from "@/components/icons";
import { useGameControls } from "@/components/keymap/store";
import { useShortcuts } from "@/components/macros/shortcuts";
import { LiveDevice, useScreenRatio } from "@/components/phone/live-device";
import { WindowEdges } from "@/components/windows/edges";
import { WindowMenu } from "@/components/windows/menu";
import { useEveryPress } from "@/components/windows/use-every-press";
import { useWindowPrefs } from "@/components/windows/use-window-prefs";
import { useWindowShape } from "@/components/windows/use-window-shape";
import { WindowSide } from "@/components/windows/window-side";
import { focusStreams } from "@/hooks/stream-plan";
import { useStreams } from "@/hooks/use-device-stream";
import {
  refreshFleet,
  useBootReport,
  useDevice,
  useFleetLoading,
  useFleetSync,
} from "@/hooks/use-devices";
import { useDeviceActions, useDevicePresets } from "@/hooks/use-fleet";
import { usePaused } from "@/hooks/use-paused";
import { useWindowVisible } from "@/hooks/use-window-visible";
import type { Device } from "@/types/device";
import type { DeviceWindowTarget } from "@/types/device-window";

/** Sent by the backend when an open device window is asked to start. */
const START_EVENT = "device-window-start";
/** Sent when a compositor starts or stops: can the desktop show through? */
const FLOATS_EVENT = "device-window-floats";

/** The transparent rim around the window, in CSS pixels: `--strip-rim`. */
const RIM = 5;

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
 * One device in its own window: its bare screen, and one strip of buttons
 * beside it. The window has no frame and always has the shape of the screen.
 */
export function DeviceWindow() {
  useFleetSync();
  const [target, setTarget] = useState<DeviceWindowTarget | null>(null);
  const [floats, setFloats] = useState(true);

  useEffect(() => {
    let live = true;
    void readTarget()
      .then((next) => {
        if (!live) return;
        setTarget(next);
        setFloats(next.floats);
      })
      .catch((error: unknown) => console.error(error));
    const unlisten = getCurrentWebviewWindow().listen<boolean>(
      FLOATS_EVENT,
      (event) => setFloats(event.payload),
    );
    return () => {
      live = false;
      void unlisten.then((stop) => stop());
    };
  }, []);

  if (!target) return <div className="device-window" data-floats="true" />;
  return (
    <Held
      deviceId={target.deviceId}
      start={target.start}
      floats={floats}
      pageEdges={target.pageEdges}
      lastCorner={target.corner}
    />
  );
}

function Held({
  deviceId,
  start,
  floats,
  pageEdges,
  lastCorner,
}: {
  deviceId: string;
  start: boolean;
  floats: boolean;
  pageEdges: boolean;
  lastCorner: number | null;
}) {
  const { t } = useTranslation();
  const device = useDevice(deviceId);
  const loading = useFleetLoading();
  const presets = useDevicePresets();
  const actions = useDeviceActions(refreshFleet);
  const visible = useWindowVisible();
  const preset = device ? presets[device.preset_id] : undefined;
  const ratio = useScreenRatio(deviceId, preset);
  const corner = useCorner(device, ratio, lastCorner);
  const menuOpen = useRef(false);
  const { prefs, setPinned, setFullScreen } = useWindowPrefs(menuOpen);
  const [menu, setMenu] = useState(false);
  menuOpen.current = menu;
  const { fullScreen } = prefs;

  useEveryPress();
  useWindowDrop(device);
  useStreams(visible ? focusStreams(device) : [], device ? [device] : []);
  useStartRequests(device, deviceId, start, actions.start);
  useWindowShape(ratio, fullScreen);
  useShortcuts(() => deviceId);

  // The name is for the system: the task bar and the window list.
  const name = device?.display_name;
  useEffect(() => {
    if (name) void getCurrentWebviewWindow().setTitle(name);
  }, [name]);

  return (
    <main
      className="device-window text-ink"
      data-floats={floats}
      data-full={fullScreen}
      data-shaped={ratio !== null}
      style={
        ratio === null
          ? undefined
          : ({ "--ratio": ratio, "--corner": corner } as CSSProperties)
      }
    >
      <div className="device-window-screen dark bg-ground text-ink">
        {device ? (
          <Screen device={device} actions={actions} />
        ) : loading ? null : (
          <p className="text-muted grid h-full place-items-center px-6 text-center text-sm text-pretty">
            {t("phone.device.goneBody")}
          </p>
        )}
      </div>
      <WindowSide fullScreen={fullScreen} hold={menu}>
        <Strip
          device={device}
          actions={actions}
          rim={floats && !fullScreen ? RIM : 0}
          menu={menu}
          onMenu={setMenu}
          pinned={prefs.pinned}
          onPin={setPinned}
          fullScreen={fullScreen}
          onFullScreen={setFullScreen}
        />
      </WindowSide>
      {fullScreen ? null : <WindowEdges page={pageEdges} />}
    </main>
  );
}

/** How round a screen is at least, as a share of its short side. */
const PHONE_CORNER = 0.08;
const TABLET_CORNER = 0.04;
/** A device that just started says zero, or nothing, for some seconds. */
const CORNER_TRIES = 4;
const CORNER_RETRY_MS = 2500;

/**
 * How round the screen is, as a share of its short side. Android draws the
 * round corners of a phone model into the picture, in black, so the window is
 * at least as round as those. A foldable has another screen when it opens,
 * so a new shape asks again.
 */
function useCorner(
  device: Device | null,
  ratio: number | null,
  last: number | null,
): number {
  const [drawn, setDrawn] = useState(last ?? 0);
  const id = device?.id;
  const running = device?.status === "running";
  const long = ratio === null ? 0 : Math.max(ratio, 1 / ratio);
  const shape = long.toFixed(2);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `shape` asks again for another screen.
  useEffect(() => {
    if (!id || !running) return;
    let live = true;
    let timer = 0;
    const ask = async (tries: number) => {
      const corner = await invoke<number>("device_screen_corners", {
        id,
      }).catch(() => 0);
      if (!live) return;
      if (corner > 0) setDrawn(corner);
      else if (tries > 1) {
        timer = window.setTimeout(() => void ask(tries - 1), CORNER_RETRY_MS);
      }
    };
    void ask(CORNER_TRIES);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [id, running, shape]);
  return Math.max(drawn, long >= 1.8 ? PHONE_CORNER : TABLET_CORNER);
}

type Actions = ReturnType<typeof useDeviceActions>;

function Screen({ device, actions }: { device: Device; actions: Actions }) {
  const presets = useDevicePresets();
  const event = useBootReport(device.id);
  return (
    <LiveDevice
      device={device}
      preset={presets[device.preset_id]}
      ladder={barrierMask(event, device.status)}
      busy={actions.busy.has(device.id)}
      onStart={() => void actions.start(device)}
      bare
    />
  );
}

interface StripProps {
  device: Device | null;
  actions: Actions;
  /** The room over and under the strip that it cannot use. */
  rim: number;
  menu: boolean;
  onMenu: (open: boolean) => void;
  pinned: boolean;
  onPin: (pinned: boolean) => void;
  fullScreen: boolean;
  onFullScreen: (fullScreen: boolean) => void;
}

function Strip({ device, ...props }: StripProps) {
  // The hooks of the keys need a device. Without one, only Close works.
  if (!device) {
    return (
      <DeviceStrip
        axis="y"
        groups={[]}
        start={
          <WindowButtons
            fullScreen={props.fullScreen}
            onFullScreen={props.onFullScreen}
          />
        }
      />
    );
  }
  return <DeviceKeysStrip device={device} {...props} />;
}

function DeviceKeysStrip({
  device,
  actions,
  rim,
  menu,
  onMenu,
  pinned,
  onPin,
  fullScreen,
  onFullScreen,
}: StripProps & { device: Device }) {
  const { t } = useTranslation();
  const height = useWindowHeight();
  const paused = usePaused(device.id);
  const game = useGameControls(device.id);
  const keys = useDeviceKeys(device, () => void actions.screenshot(device));
  const trigger = useRef<HTMLButtonElement>(null);
  // A key shows only when it does something.
  const live = device.status === "running" && !paused;
  const { shown, folded } = foldKeys(
    height - 2 * rim - (fullScreen ? FULL_MARGIN : 0),
  );

  return (
    <>
      <DeviceStrip
        axis="y"
        keys={keys}
        groups={live ? shown : []}
        start={
          <WindowButtons fullScreen={fullScreen} onFullScreen={onFullScreen} />
        }
        end={
          <StripButton
            ref={trigger}
            label={t("deviceWindow.more")}
            aria-haspopup="menu"
            aria-expanded={menu}
            className={menu ? "bg-raised" : undefined}
            onClick={() => onMenu(!menu)}
          >
            <More className="size-5" />
          </StripButton>
        }
      />
      {menu ? (
        <WindowMenu
          trigger={trigger}
          onClose={() => onMenu(false)}
          device={device}
          live={live}
          game={game}
          keys={keys}
          folded={folded}
          pinned={pinned}
          onPin={onPin}
          fullScreen={fullScreen}
          onFullScreen={onFullScreen}
          actions={actions}
        />
      ) : null}
    </>
  );
}

/** Over and under the strip in full screen, in CSS pixels, both together. */
const FULL_MARGIN = 24;

/** Close and Minimize. In full screen, the way out is in place of Minimize. */
function WindowButtons({
  fullScreen,
  onFullScreen,
}: {
  fullScreen: boolean;
  onFullScreen: (fullScreen: boolean) => void;
}) {
  const { t } = useTranslation();
  return (
    <>
      <StripButton
        small
        label={t("deviceWindow.close")}
        onClick={() => void getCurrentWebviewWindow().close()}
      >
        <Close className="size-4" />
      </StripButton>
      {fullScreen ? (
        <StripButton
          small
          label={t("deviceWindow.leaveFullScreen")}
          onClick={() => onFullScreen(false)}
        >
          <ExitFullScreen className="size-4" />
        </StripButton>
      ) : (
        <StripButton
          small
          label={t("deviceWindow.minimize")}
          onClick={() => void getCurrentWebviewWindow().minimize()}
        >
          <Minimize className="size-4" />
        </StripButton>
      )}
    </>
  );
}

function onWindowSize(listener: () => void) {
  window.addEventListener("resize", listener);
  return () => window.removeEventListener("resize", listener);
}

function useWindowHeight(): number {
  return useSyncExternalStore(
    onWindowSize,
    () => window.innerHeight,
    () => 0,
  );
}

/**
 * Start the device when the window was opened to launch it, or is asked to
 * later. A request is used up when the device starts, or when it is seen
 * live, so a device the user stops here does not start again by itself.
 *
 * The list can still say that a device runs which ended with the last
 * session. The first full check (`refresh_device_status`) corrects that, so
 * a live device uses up the request only after it.
 */
function useStartRequests(
  device: Device | null,
  deviceId: string,
  start: boolean,
  run: (device: Device) => Promise<void>,
) {
  const wanted = useRef(start);
  const [asks, setAsks] = useState(0);
  const [checked, setChecked] = useState(!start);

  useEffect(() => {
    if (!start) return;
    let live = true;
    const done = () => {
      if (live) setChecked(true);
    };
    void invoke("refresh_device_status").then(done, done);
    return () => {
      live = false;
    };
  }, [start]);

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
      checked &&
      (status === "running" ||
        status === "booting" ||
        status === "not_responding")
    ) {
      wanted.current = false;
    }
  }, [status, asks, checked, run]);
}
