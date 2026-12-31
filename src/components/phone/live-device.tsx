"use client";

import { invoke } from "@tauri-apps/api/core";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { useTileInput } from "@/components/canvas/use-tile-input";
import { BARRIERS, firstPending } from "@/components/fleet-strip/barriers";
import { Power } from "@/components/icons";
import { EditorOverlay } from "@/components/keymap/editor-overlay";
import { EditorPanel } from "@/components/keymap/editor-panel";
import { useKeymapEditor } from "@/components/keymap/editor-state";
import { GameBar } from "@/components/keymap/game-bar";
import { KeyHints } from "@/components/keymap/hints";
import {
  useEditing,
  useGameControls,
  useKeymaps,
} from "@/components/keymap/store";
import { useKeymap } from "@/components/keymap/use-keymap";
import { MacroGlass } from "@/components/macros/glass";
import { PendingMark } from "@/components/motion/pending-mark";
import { Pill } from "@/components/phone/screen";
import { PausedVeil } from "@/components/vmstate/paused-veil";
import { rotationChannel } from "@/hooks/use-device-state";
import {
  subscribePicture,
  useStale,
  useTileStream,
} from "@/hooks/use-device-stream";
import { messageOf } from "@/hooks/use-fleet";
import { useMotionReduced } from "@/hooks/use-motion-preference";
import { usePaused } from "@/hooks/use-paused";
import { useAppSettings } from "@/hooks/use-settings";
import { DURATION, EASE } from "@/lib/motion";
import { showErrorToast } from "@/lib/toast-utils";
import { cn } from "@/lib/utils";
import type { Device, DevicePreset } from "@/types/device";
import type { Rotation, RotationState } from "@/types/sensors";

/**
 * One device, held: the live screen in its frame.
 *
 * The picture is drawn to a canvas as frames arrive, with no React render per
 * frame. The frame takes the shape of the picture, so a landscape or tablet
 * screen fills it. Until the first frame the glass shows what the device is
 * doing: the boot ladder, or the screen its snapshot will bring back.
 */

const EASE_OUT = `cubic-bezier(${EASE.out.join(",")})`;
const FRAME_HEIGHT = "min(31rem, 58vh)";
const FULL_HEIGHT = "max(20rem, calc(100dvh - 13rem))";

/** Statuses as P1 names them; a record from before them never has these. */
const STOPPING = "stopping";
const NOT_RESPONDING = "not_responding";

/** Errors the user dismissed, by device, until the device fails again. */
const dismissed = new Map<string, string>();

interface LiveDeviceProps {
  device: Device;
  preset: DevicePreset | undefined;
  /** The boot barriers as a mask, from `barrierMask`. */
  ladder: number;
  busy: boolean;
  onStart: () => void;
  /**
   * The screen alone, for a window that is only the screen: it fills its
   * parent, which has the shape and the corners. Without a frame, and with
   * only the notes that need an answer, on the glass. The screen takes the
   * keyboard by itself.
   */
  bare?: boolean;
  /** Directly under the screen: the keys of the device. */
  children?: ReactNode;
}

/**
 * Width over height of the device's screen: of the picture, else of the
 * model. `null` while neither is known.
 */
export function useScreenRatio(
  deviceId: string,
  preset: DevicePreset | undefined,
): number | null {
  const { width, height } = useTileStream(deviceId);
  if (width > 0 && height > 0) return width / height;
  return preset ? preset.width / preset.height : null;
}

export function LiveDevice({
  device,
  preset,
  ladder,
  busy,
  onStart,
  bare = false,
  children,
}: LiveDeviceProps) {
  const { t } = useTranslation();
  const settings = useAppSettings();
  const reduced = useMotionReduced();
  const stream = useTileStream(device.id);
  const stale = useStale(device.id);
  const status: string = device.status;
  // A paused device keeps its last frame and takes no input.
  const paused = usePaused(device.id);
  const armed = status === "running" && !paused;
  const glass = useRef<HTMLDivElement>(null);
  const frame = useRef<HTMLDivElement>(null);
  const live = useRef<HTMLCanvasElement>(null);
  const poster = useRef<HTMLCanvasElement>(null);
  const editing = useEditing(device.id);
  const input = useTileInput(device, armed && !editing, glass);
  const [captured, setCaptured] = useState(false);

  const width = stream.width || preset?.width || 9;
  const height = stream.height || preset?.height || 19.5;
  const ratio = width / height;
  const keymap = useKeymap(device.id, armed, glass, ratio, input.push);
  const editor = useKeymapEditor(
    device.id,
    editing,
    keymap.package,
    keymap.profile,
  );
  const { settings: keymapSettings } = useKeymaps();
  const gameBar = useGameControls(device.id);
  const landscape = ratio > 1;
  const frameHeight = settings.deviceFullHeight ? FULL_HEIGHT : FRAME_HEIGHT;

  useLivePicture(device.id, live, stream.hasPicture, reduced);
  const hasPoster = usePoster(device, stream.hasPicture, poster);
  useTurn(frame, landscape, reduced || bare);
  useKeyboard(glass, bare && armed);
  useFollowScreen(device.id, armed && stream.streaming);

  const held = (
    <div
      ref={frame}
      data-device-frame={device.id}
      className={
        bare
          ? "relative h-full rounded-[inherit]"
          : "device-arrive dark bg-panel relative rounded-[2.25rem] p-2 shadow-[0_30px_60px_-30px_var(--cast-far)]"
      }
      style={
        bare
          ? undefined
          : {
              // The frame adds 1rem around the glass in each direction.
              width: `min(100%, calc(${frameHeight} * ${ratio} + 1rem))`,
            }
      }
    >
      <div
        ref={glass}
        role="application"
        tabIndex={armed ? 0 : -1}
        aria-label={
          armed
            ? t("phone.device.screenLive", { name: device.display_name })
            : t("phone.device.screen", { name: device.display_name })
        }
        aria-describedby={captured ? `${device.id}-captured` : undefined}
        // In its own window the screen has the keyboard all the time.
        data-focus-ring={bare ? "none" : undefined}
        onFocus={() => setCaptured(armed)}
        onBlur={() => {
          setCaptured(false);
          keymap.onBlur();
        }}
        onPointerDown={(event) => {
          if (editing || keymap.onPointerDown(event)) return;
          input.onPointerDown(event);
        }}
        onPointerMove={input.onPointerMove}
        onPointerUp={(event) => {
          if (keymap.onPointerUp(event)) return;
          input.onPointerUp(event);
        }}
        onPointerCancel={input.onPointerCancel}
        onKeyDown={(event) => {
          if (editing) return;
          if (keymap.onKeyDown(event) || input.onKeyDown(event)) {
            event.stopPropagation();
          }
        }}
        onKeyUp={(event) => {
          if (keymap.onKeyUp(event)) event.stopPropagation();
        }}
        className={cn(
          "bg-ground relative w-full touch-none overflow-hidden outline-none select-none",
          bare ? "h-full rounded-[inherit]" : "rounded-[1.75rem]",
          armed && !bare && "cursor-crosshair",
        )}
        style={bare ? undefined : { aspectRatio: `${width} / ${height}` }}
      >
        <canvas ref={poster} className="absolute inset-0 h-full w-full" />
        <canvas ref={live} className="absolute inset-0 h-full w-full" />

        {status === "stopped" || status === "error" ? (
          <div className="absolute inset-0 flex flex-col items-center justify-center gap-4 px-6 text-center">
            <button
              type="button"
              onClick={onStart}
              disabled={busy}
              aria-label={t("phone.fleet.start")}
              className="pill bg-ink text-ground grid size-20 place-items-center rounded-full disabled:opacity-(--disabled)"
            >
              {busy ? (
                <PendingMark className="size-8" />
              ) : (
                <Power className="size-8" weight={2} />
              )}
            </button>
            {bare ? (
              <DeviceError device={device} />
            ) : (
              <p className="text-muted text-sm">
                {busy
                  ? t("phone.fleet.starting")
                  : t("phone.device.tapToStart")}
              </p>
            )}
          </div>
        ) : null}

        {status === STOPPING ? (
          <GlassNote>
            <PendingMark className="text-ink size-6" />
            {t("phone.fleet.stopping")}
          </GlassNote>
        ) : null}

        {status === "booting" && !hasPoster ? (
          <BootLadder ladder={ladder} />
        ) : null}

        {status === NOT_RESPONDING && !stream.hasPicture ? (
          <GlassNote>{t("phone.device.notResponding")}</GlassNote>
        ) : null}

        {armed && !stream.hasPicture && !hasPoster ? (
          <GlassNote bottom>
            {stream.problem
              ? t("phone.device.screenRetrying")
              : t("phone.device.connecting")}
          </GlassNote>
        ) : null}

        {keymap.playing && keymap.profile ? (
          <KeyHints
            profile={keymap.profile}
            mode={keymapSettings.hints}
            aiming={keymap.aiming}
          />
        ) : null}
        {editing && armed ? <EditorOverlay editor={editor} /> : null}
        <PausedVeil device={device} />

        {captured && !bare ? <CaptureRing reduced={reduced} /> : null}
        {armed ? <MacroGlass deviceId={device.id} /> : null}
        {bare && armed ? (
          <BareNotes
            stale={stale}
            noControls={keymap.on && !keymap.profile && keymap.package !== null}
          />
        ) : null}
      </div>
    </div>
  );

  if (bare) {
    return (
      <>
        {held}
        <p id={`${device.id}-captured`} aria-live="polite" className="sr-only">
          {captured ? t("phone.device.captured") : ""}
        </p>
      </>
    );
  }

  const game = armed ? (
    editing ? (
      <div className="flex w-full justify-center">
        <EditorPanel
          deviceId={device.id}
          pkg={keymap.package}
          editor={editor}
          onSaved={keymap.refresh}
        />
      </div>
    ) : gameBar ? (
      <GameBar deviceId={device.id} keymap={keymap} />
    ) : null
  ) : null;

  const below = (
    <>
      {game}
      <Caption
        id={`${device.id}-captured`}
        captured={captured}
        pending={input.pending}
        stale={stale && armed}
        problem={stream.problem}
      />
      <DeviceError device={device} />
    </>
  );

  return (
    <div className="flex flex-col items-center gap-3 px-5 pb-5">
      {held}
      {children}
      {below}
    </div>
  );
}

/** Give the screen the keyboard, unless another control has it. */
function useKeyboard(
  glass: React.RefObject<HTMLDivElement | null>,
  active: boolean,
) {
  useEffect(() => {
    if (!active) return;
    const take = () => {
      const focused = document.activeElement;
      if (!focused || focused === document.body) {
        glass.current?.focus({ preventScroll: true });
      }
    };
    take();
    // A control that goes away (a menu) leaves the focus on the page.
    const onOut = () => window.setTimeout(take);
    window.addEventListener("focus", take);
    document.addEventListener("focusout", onOut);
    return () => {
      window.removeEventListener("focus", take);
      document.removeEventListener("focusout", onOut);
    };
  }, [glass, active]);
}

/** How often the view asks which way the guest screen draws. */
const FOLLOW_MS = 2000;

/** What `follow_screen` saw and did. */
interface Followed {
  shows: Rotation | null;
  turned: RotationState | null;
}

/**
 * Turn the device with its screen when an app turns the screen by itself,
 * such as a game that runs only in landscape. Without this, the picture lies
 * on its side until the user turns the device by hand. Runs only while the
 * picture streams, so a hidden view asks nothing.
 */
function useFollowScreen(deviceId: string, active: boolean) {
  useEffect(() => {
    if (!active) return;
    let live = true;
    let timer = 0;
    let seen: Rotation | null = null;
    const step = async () => {
      try {
        const followed = await invoke<Followed>("follow_screen", {
          deviceId,
          seen,
        });
        if (!live) return;
        seen = followed.shows ?? seen;
        if (followed.turned) rotationChannel.put(deviceId, followed.turned);
      } catch {
        /* A missed read is tried again at the next step. */
      }
      if (live) timer = window.setTimeout(step, FOLLOW_MS);
    };
    timer = window.setTimeout(step, FOLLOW_MS / 4);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [deviceId, active]);
}

/* -------------------------------------------------------------------------
 * The picture
 * ---------------------------------------------------------------------- */

/**
 * Size a canvas to its layout box at the screen's pixel density. The layout
 * size, not the drawn one, so a frame in the middle of a turn is not measured
 * sideways.
 */
function fit(canvas: HTMLCanvasElement) {
  const scale = window.devicePixelRatio || 1;
  const width = Math.max(1, Math.round(canvas.clientWidth * scale));
  const height = Math.max(1, Math.round(canvas.clientHeight * scale));
  if (canvas.width !== width || canvas.height !== height) {
    canvas.width = width;
    canvas.height = height;
  }
}

function paint(canvas: HTMLCanvasElement, image: CanvasImageSource) {
  fit(canvas);
  const context = canvas.getContext("2d");
  if (!context) return;
  context.imageSmoothingQuality = "high";
  context.drawImage(image, 0, 0, canvas.width, canvas.height);
}

/**
 * Draw each frame as it arrives. The first frame after the glass had none
 * comes up from 0.35 and 2.5% large over 360ms, so the glass lights and the
 * boot art or poster under it blends into the live picture. A device whose
 * picture goes (it stopped) fades out over 220ms, then has a clear canvas.
 */
function useLivePicture(
  deviceId: string,
  canvas: React.RefObject<HTMLCanvasElement | null>,
  hasPicture: boolean,
  reduced: boolean,
) {
  const shown = useRef(false);
  const last = useRef<ImageBitmap | null>(null);

  // The picture goes: a lit glass powers down (fades and settles back a
  // hair), then clears. Under reduced motion it clears at once.
  useEffect(() => {
    if (hasPicture) return;
    const element = canvas.current;
    const wasLit = shown.current;
    shown.current = false;
    last.current = null;
    const clear = () =>
      element?.getContext("2d")?.clearRect(0, 0, element.width, element.height);
    if (!element || !wasLit || reduced) {
      clear();
      return;
    }
    const off = element.animate(
      [
        { opacity: 1, transform: "none" },
        { opacity: 0, transform: "scale(0.985)" },
      ],
      { duration: DURATION.state * 1000, easing: EASE_OUT, fill: "forwards" },
    );
    let live = true;
    off.finished.then(
      () => {
        if (!live) return;
        clear();
        off.cancel();
      },
      () => {},
    );
    return () => {
      // A new picture may already be drawn; leave it, stop the fade.
      live = false;
      off.cancel();
    };
  }, [hasPicture, canvas, reduced]);

  useEffect(() => {
    const unsubscribe = subscribePicture(deviceId, (picture) => {
      const element = canvas.current;
      if (!element) return;
      last.current = picture.bitmap;
      paint(element, picture.bitmap);
      if (!shown.current && !reduced) {
        // The glass lights: the first picture comes up from dim and a
        // hair large, as a panel does when it powers on.
        element.animate(
          [
            { opacity: 0.35, transform: "scale(1.025)" },
            { opacity: 1, transform: "none" },
          ],
          { duration: DURATION.layout * 1000, easing: EASE_OUT },
        );
      }
      shown.current = true;
    });
    const resize = new ResizeObserver(() => {
      if (last.current && canvas.current) paint(canvas.current, last.current);
    });
    if (canvas.current) resize.observe(canvas.current);
    return () => {
      unsubscribe();
      resize.disconnect();
    };
  }, [deviceId, canvas, reduced]);
}

/**
 * The screen the device's boot snapshot holds, until the first live frame.
 * A cold boot has none, and the glass shows the boot ladder. Returns whether
 * a poster is on the glass.
 */
function usePoster(
  device: Device,
  hasPicture: boolean,
  canvas: React.RefObject<HTMLCanvasElement | null>,
): boolean {
  const status: string = device.status;
  const wanted = !hasPicture && (status === "booting" || status === "running");
  const [shown, setShown] = useState(false);
  useEffect(() => {
    const element = canvas.current;
    const clear = () =>
      element?.getContext("2d")?.clearRect(0, 0, element.width, element.height);
    if (!wanted) {
      // The first live frame fades in over the poster; clear it after.
      const timer = window.setTimeout(() => {
        clear();
        setShown(false);
      }, DURATION.state * 1000);
      return () => window.clearTimeout(timer);
    }
    let live = true;
    void invoke<ArrayBuffer>("device_poster", { id: device.id })
      .then(async (bytes) => {
        if (!live || bytes.byteLength === 0) return;
        const bitmap = await createImageBitmap(
          new Blob([bytes], { type: "image/png" }),
        );
        if (!live || !element) return;
        paint(element, bitmap);
        setShown(true);
      })
      .catch(() => {
        /* No poster is a normal state; the glass shows the boot instead. */
      });
    return () => {
      live = false;
    };
  }, [wanted, device.id, canvas]);
  return shown && wanted;
}

/**
 * Turn the frame when the device turns: the new shape starts a quarter turn
 * back at the old size and turns into place over 360ms.
 */
function useTurn(
  frame: React.RefObject<HTMLDivElement | null>,
  landscape: boolean,
  reduced: boolean,
) {
  const previous = useRef<{ landscape: boolean; box: DOMRect } | null>(null);
  useEffect(() => {
    const element = frame.current;
    if (!element) return;
    const box = element.getBoundingClientRect();
    const before = previous.current;
    previous.current = { landscape, box };
    if (!before || before.landscape === landscape || reduced) return;
    const scale = before.box.height / Math.max(box.width, 1);
    for (const running of element.getAnimations()) {
      if (running.id === "device-turn") running.cancel();
    }
    const turn = element.animate(
      [
        { transform: `rotate(${landscape ? -90 : 90}deg) scale(${scale})` },
        { transform: "none" },
      ],
      { duration: DURATION.layout * 1000, easing: EASE_OUT },
    );
    turn.id = "device-turn";
  }, [frame, landscape, reduced]);
}

/* -------------------------------------------------------------------------
 * Around the picture
 * ---------------------------------------------------------------------- */

/** A line of text on the glass, centred, or near the bottom. */
function GlassNote({
  children,
  bottom = false,
}: {
  children: React.ReactNode;
  bottom?: boolean;
}) {
  return (
    <div
      className={cn(
        "absolute inset-0 flex flex-col items-center gap-3 px-6 text-center",
        bottom ? "justify-end pb-10" : "justify-center",
      )}
    >
      <p className="text-muted flex flex-col items-center gap-3 text-sm text-pretty">
        {children}
      </p>
    </div>
  );
}

/** On a bare screen: what is wrong with the picture or with the controls. */
function BareNotes({
  stale,
  noControls,
}: {
  stale: boolean;
  noControls: boolean;
}) {
  const { t } = useTranslation();
  const note = stale
    ? t("phone.device.stale")
    : noControls
      ? t("keymap.bar.noProfile")
      : null;
  if (!note) return null;
  return (
    <div className="pointer-events-none absolute inset-x-0 bottom-0 flex justify-center p-3">
      <p
        role="status"
        className="bg-ground text-ink rounded-lg px-3 py-2 text-center text-xs text-pretty"
      >
        {note}
      </p>
    </div>
  );
}

/** The keyboard goes to the device: the frame's ring goes from 1px to 2px. */
function CaptureRing({ reduced }: { reduced: boolean }) {
  const ring = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    if (reduced) return;
    ring.current?.animate([{ opacity: 0.5 }, { opacity: 1 }], {
      duration: DURATION.feedback * 1000,
      easing: EASE_OUT,
    });
  }, [reduced]);
  return (
    <span
      ref={ring}
      aria-hidden="true"
      className="pointer-events-none absolute inset-0 rounded-[1.75rem] shadow-[inset_0_0_0_2px_var(--ink)]"
    />
  );
}

/** What the screen is doing that the picture does not show. */
function Caption({
  id,
  captured,
  pending,
  stale,
  problem,
}: {
  id: string;
  captured: boolean;
  pending: number;
  stale: boolean;
  problem: string | null;
}) {
  const { t } = useTranslation();
  const lines: string[] = [];
  if (stale) lines.push(t("phone.device.stale"));
  if (pending > 0) lines.push(t("phone.device.typing", { count: pending }));
  else if (captured) lines.push(t("phone.device.captured"));
  return (
    <div className="flex min-h-5 w-full flex-col items-center gap-1 text-center">
      <p id={id} aria-live="polite" className="text-muted text-xs text-pretty">
        {lines.join(" ")}
      </p>
      {stale && problem ? (
        <p className="text-faint font-data max-w-full text-xs break-words">
          {problem}
        </p>
      ) : null}
    </div>
  );
}

/** A failed device: its whole error, the log behind it, and Dismiss. */
function DeviceError({ device }: { device: Device }) {
  const { t } = useTranslation();
  const message = device.error_message ?? t("common.status.error");
  const [hidden, setHidden] = useState(
    () => dismissed.get(device.id) === message,
  );
  useEffect(() => {
    setHidden(dismissed.get(device.id) === message);
  }, [device.id, message]);

  if (device.status !== "error" || hidden) return null;

  const showLog = async () => {
    try {
      const opened = await invoke<boolean>("open_device_log", {
        id: device.id,
      });
      if (!opened) showErrorToast(t("phone.device.noLog"));
    } catch (error) {
      showErrorToast(t("phone.device.logFailed"), messageOf(error));
    }
  };

  return (
    <div className="flex w-full flex-col items-center gap-2 text-center">
      <p className="text-ink text-sm break-words text-pretty">{message}</p>
      <div className="flex gap-2">
        <Pill size="sm" onClick={() => void showLog()}>
          {t("phone.device.showLog")}
        </Pill>
        <Pill
          size="sm"
          tone="ghost"
          onClick={() => {
            dismissed.set(device.id, message);
            setHidden(true);
          }}
        >
          {t("phone.device.dismiss")}
        </Pill>
      </div>
    </div>
  );
}

/** The four boot barriers as rungs. The label names the one the boot waits on. */
function BootLadder({ ladder }: { ladder: number }) {
  const { t } = useTranslation();
  const pending = firstPending(ladder);
  return (
    <div className="absolute inset-0 flex flex-col items-center justify-center gap-5 px-8">
      <div className="flex w-full max-w-[13rem] gap-1.5">
        {BARRIERS.map((barrier, index) => {
          const passed = (ladder & (1 << index)) !== 0;
          return (
            <span
              key={barrier}
              className="bg-track relative h-1.5 flex-1 overflow-hidden rounded-full"
            >
              <span
                className={cn(
                  "bg-ink absolute inset-0 origin-left rounded-full transition-transform duration-[420ms] ease-[var(--ease-out)]",
                  !passed && (index === pending ? "boot-sweep" : "scale-x-0"),
                )}
              />
            </span>
          );
        })}
      </div>
      <p className="text-muted text-center text-xs">
        {pending < BARRIERS.length
          ? t(`phone.device.bootStep.${BARRIERS[pending]}`)
          : t("common.status.running")}
      </p>
    </div>
  );
}
