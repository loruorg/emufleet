"use client";

import { invoke } from "@tauri-apps/api/core";
import { readText } from "@tauri-apps/plugin-clipboard-manager";
import {
  type RefObject,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";

import { InputQueue, type InputStep } from "@/components/canvas/input-queue";
import { useDrivenGroup } from "@/components/fleet/sync-store";
import {
  spreadOf,
  twoFingers,
  WHEEL_SPREAD,
  wheelSpread,
} from "@/components/keymap/model";
import { messageOf } from "@/hooks/use-fleet";
import { isMacPlatform } from "@/lib/format";
import { showErrorToast } from "@/lib/toast-utils";
import type { Device } from "@/types/device";
import type { Fraction } from "@/types/keymap";
import type { InputOutcome, PointerPhase, TilePoint } from "@/types/stream";

/**
 * Driving a device from its screen.
 *
 * **Coordinates never leave tile space.** A point is sent as "here, in a box
 * this big", and the backend maps it through the device's real screen size,
 * rotation included. The box is the picture itself, so the fit is `contain`
 * with no bars.
 *
 * **A gesture is live.** The finger goes down when the pointer does, moves
 * while it moves and lifts when it lifts, so a drag scrolls as it is made
 * and a long press opens its menu while the pointer is still down.
 *
 * **Everything goes through one ordered queue** ({@link InputQueue}): typed
 * text cannot arrive after the Enter that follows it, pointer moves and wheel
 * deltas fold together while a step is in flight, and a held key sends its
 * repeats as one command.
 *
 * **A sync group leader fans out.** While the device leads a sync group that
 * is on, keys and text go to the whole group, and a pointer gesture is sent
 * as one tap or swipe to every device when the pointer lifts. Two-finger
 * gestures and game controls go to the group live, step by step.
 *
 * **Two fingers from the mouse.** Ctrl+drag (also ⌘+drag on macOS) pinches
 * around the screen center: one finger under the pointer, one mirrored.
 * Shift+Ctrl+drag turns with two fingers at a fixed distance. Ctrl+wheel,
 * and a trackpad pinch, zooms in and out.
 */

/** How long typed characters gather before they are sent as one string. */
const FLUSH_MS = 340;
const MAX_TEXT_LEN = 4096;
/** One line of wheel scroll, in CSS pixels, for a wheel that counts lines. */
const LINE_PX = 16;
/** A synced gesture that moves less than this, in CSS pixels, is a tap. */
const TAP_SLOP_PX = 8;
/** A wheel pinch lifts its fingers when the wheel rests this long. */
const WHEEL_REST_MS = 180;
/** The screen center, where two-finger gestures turn and zoom. */
const CENTER: Fraction = { x: 0.5, y: 0.5 };
/** The two fingers of a mouse pinch. Game controls use 2 to 9. */
const PINCH_FINGERS = [0, 1] as const;

/** Keys that go to the device by name. Arrow keys drive the D-pad. */
const NAMED_KEYS: Record<string, string> = {
  Enter: "ENTER",
  Escape: "BACK",
  ArrowUp: "DPAD_UP",
  ArrowDown: "DPAD_DOWN",
  ArrowLeft: "DPAD_LEFT",
  ArrowRight: "DPAD_RIGHT",
  Delete: "FORWARD_DEL",
  Home: "MOVE_HOME",
  End: "MOVE_END",
  PageUp: "PAGE_UP",
  PageDown: "PAGE_DOWN",
};

function pointIn(element: HTMLElement, x: number, y: number): TilePoint {
  const box = element.getBoundingClientRect();
  return {
    tile: { width: box.width, height: box.height },
    x: x - box.left,
    y: y - box.top,
    fit: "contain",
  };
}

/** Where a pointer is, as fractions of the element, and the element's aspect. */
function fractionIn(
  element: HTMLElement,
  x: number,
  y: number,
): { at: Fraction; aspect: number } {
  const box = element.getBoundingClientRect();
  const width = Math.max(box.width, 1);
  const height = Math.max(box.height, 1);
  return {
    at: { x: (x - box.left) / width, y: (y - box.top) / height },
    aspect: width / height,
  };
}

/** The modifier that turns a drag or the wheel into two fingers. */
function pinchKey(event: { ctrlKey: boolean; metaKey: boolean }): boolean {
  return event.ctrlKey || (isMacPlatform() && event.metaKey);
}

function clampInto(value: number, size: number): number {
  return Math.min(Math.max(value, 0), Math.max(size - 1, 0));
}

export interface TileInput {
  onPointerDown: (event: React.PointerEvent<HTMLElement>) => void;
  onPointerMove: (event: React.PointerEvent<HTMLElement>) => void;
  onPointerUp: (event: React.PointerEvent<HTMLElement>) => void;
  onPointerCancel: (event: React.PointerEvent<HTMLElement>) => void;
  /** Returns `false` when the key was not for the device. */
  onKeyDown: (event: React.KeyboardEvent<HTMLElement>) => boolean;
  /** How many typed characters wait to be sent. The characters are not shown. */
  pending: number;
  /** Queue one step behind the input already waiting. */
  push: (step: InputStep) => void;
}

/**
 * Pointer, wheel and keyboard input for one device screen. `armed` is true
 * while the device runs; `surface` is the element that shows its picture.
 */
export function useTileInput(
  device: Device,
  armed: boolean,
  surface: RefObject<HTMLElement | null>,
): TileInput {
  const { t } = useTranslation();
  const deviceId = device.id;
  const name = device.display_name;
  const buffer = useRef("");
  const timer = useRef<number | null>(null);
  const down = useRef<TilePoint | null>(null);
  // Where and when a synced gesture started; it is sent on release.
  const gesture = useRef<{ from: TilePoint; at: number } | null>(null);
  // A two-finger gesture from the mouse: the spread to keep when it turns.
  const pinch = useRef<{ turn: { spread: number } | null } | null>(null);
  const [pending, setPending] = useState(0);
  const group = useDrivenGroup(deviceId);
  const groupRef = useRef(group);
  groupRef.current = group;

  const queue = useRef<InputQueue | null>(null);
  const failed = useCallback(
    (error: unknown) =>
      showErrorToast(t("canvas.toast.inputFailed", { name }), messageOf(error)),
    [t, name],
  );
  // The queue outlives a rename or a language change; it reads these live.
  const live = useRef({ failed, t });
  live.current = { failed, t };

  // One queue per device. A new device gets a new queue, so its input never
  // waits behind the last device's.
  useEffect(() => {
    const send = async (step: InputStep) => {
      const outcome = await sendStep(deviceId, step, groupRef.current);
      if (
        outcome?.outsidePicture &&
        step.kind === "pointer" &&
        step.phase === "down"
      ) {
        showErrorToast(live.current.t("canvas.tile.offPicture"));
      }
    };
    queue.current = new InputQueue(send, (error) => live.current.failed(error));
    return () => {
      queue.current = null;
    };
  }, [deviceId]);

  const push = useCallback((step: InputStep) => {
    queue.current?.push(step);
  }, []);

  const flush = useCallback(() => {
    if (timer.current !== null) {
      window.clearTimeout(timer.current);
      timer.current = null;
    }
    const text = buffer.current;
    buffer.current = "";
    setPending(0);
    if (text.length > 0) push({ kind: "text", text });
  }, [push]);

  // A screen that loses its device must not sit on characters already typed.
  useEffect(() => {
    if (!armed) flush();
  }, [armed, flush]);

  useEffect(
    () => () => {
      if (timer.current !== null) window.clearTimeout(timer.current);
    },
    [],
  );

  const type = useCallback(
    (text: string) => {
      if (buffer.current.length + text.length > MAX_TEXT_LEN) return;
      buffer.current += text;
      setPending(buffer.current.length);
      if (timer.current !== null) window.clearTimeout(timer.current);
      timer.current = window.setTimeout(flush, FLUSH_MS);
    },
    [flush],
  );

  const key = useCallback(
    (name: string) => {
      flush();
      push({ kind: "key", key: name, times: 1 });
    },
    [flush, push],
  );

  // The wheel needs a listener that is not passive, so the app page does not
  // scroll under the device.
  useEffect(() => {
    const element = surface.current;
    if (!element || !armed) return;
    let wheel: { spread: number; timer: number } | null = null;
    const two = (phase: "down" | "move" | "up", fingers: Fraction[]) => {
      fingers.forEach((at, index) => {
        push({
          kind: "pointer",
          phase,
          at: { tile: { width: 1, height: 1 }, x: at.x, y: at.y, fit: "fill" },
          finger: PINCH_FINGERS[index],
          sync: groupRef.current !== null,
        });
      });
    };
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      const unit = event.deltaMode === 1 ? LINE_PX : 1;
      if (pinchKey(event)) {
        const { aspect } = fractionIn(element, event.clientX, event.clientY);
        const across = (spread: number) =>
          twoFingers({ x: CENTER.x + spread, y: CENTER.y }, CENTER, aspect, {
            spread,
          });
        if (!wheel) {
          wheel = { spread: WHEEL_SPREAD.start, timer: 0 };
          two("down", across(wheel.spread));
        }
        const session = wheel;
        session.spread = wheelSpread(session.spread, event.deltaY * unit);
        two("move", across(session.spread));
        window.clearTimeout(session.timer);
        session.timer = window.setTimeout(() => {
          wheel = null;
          two("up", across(session.spread));
        }, WHEEL_REST_MS);
        return;
      }
      push({
        kind: "scroll",
        at: pointIn(element, event.clientX, event.clientY),
        dx: event.deltaX * unit,
        dy: event.deltaY * unit,
      });
    };
    element.addEventListener("wheel", onWheel, { passive: false });
    return () => {
      element.removeEventListener("wheel", onWheel);
      if (wheel) {
        window.clearTimeout(wheel.timer);
        two("up", [CENTER, CENTER]);
      }
    };
  }, [surface, armed, push]);

  /** One step of a mouse pinch or turn: both fingers, live to the group. */
  const pinchStep = useCallback(
    (phase: PointerPhase, event: React.PointerEvent<HTMLElement>) => {
      const state = pinch.current;
      if (!state) return;
      const { at, aspect } = fractionIn(
        event.currentTarget,
        event.clientX,
        event.clientY,
      );
      const fingers = twoFingers(at, CENTER, aspect, state.turn);
      fingers.forEach((finger, index) => {
        push({
          kind: "pointer",
          phase,
          at: {
            tile: { width: 1, height: 1 },
            x: finger.x,
            y: finger.y,
            fit: "fill",
          },
          finger: PINCH_FINGERS[index],
          sync: groupRef.current !== null,
        });
      });
    },
    [push],
  );

  const pointer = useCallback(
    (phase: PointerPhase, event: React.PointerEvent<HTMLElement>) => {
      const at = pointIn(event.currentTarget, event.clientX, event.clientY);
      if (pinch.current) {
        pinchStep(phase, event);
        if (phase === "up" || phase === "cancel") pinch.current = null;
        return at;
      }
      if (groupRef.current === null) {
        push({ kind: "pointer", phase, at });
        return at;
      }
      if (phase === "down") {
        gesture.current = { from: at, at: event.timeStamp };
      } else if (phase === "up" && gesture.current) {
        const { from, at: start } = gesture.current;
        push({
          kind: "gesture",
          from,
          to: at,
          ms: Math.max(1, Math.round(event.timeStamp - start)),
        });
      }
      if (phase === "up" || phase === "cancel") gesture.current = null;
      return at;
    },
    [push, pinchStep],
  );

  const onPointerDown = useCallback(
    (event: React.PointerEvent<HTMLElement>) => {
      if (!armed || event.button !== 0) return;
      // Capture the pointer, so the gesture still ends on this screen when
      // the pointer leaves it.
      try {
        event.currentTarget.setPointerCapture(event.pointerId);
      } catch {
        /* A pointer that has already gone; the gesture ends normally. */
      }
      event.currentTarget.focus({ preventScroll: true });
      flush();
      if (pinchKey(event)) {
        const { at, aspect } = fractionIn(
          event.currentTarget,
          event.clientX,
          event.clientY,
        );
        pinch.current = {
          turn: event.shiftKey
            ? { spread: spreadOf(at, CENTER, aspect) }
            : null,
        };
      }
      down.current = pointer("down", event);
    },
    [armed, flush, pointer],
  );

  const onPointerMove = useCallback(
    (event: React.PointerEvent<HTMLElement>) => {
      if (!down.current) return;
      down.current = pointer("move", event);
    },
    [pointer],
  );

  const end = useCallback(
    (phase: PointerPhase, event: React.PointerEvent<HTMLElement>) => {
      if (!down.current) return;
      if (event.currentTarget.hasPointerCapture?.(event.pointerId)) {
        event.currentTarget.releasePointerCapture(event.pointerId);
      }
      down.current = null;
      pointer(phase, event);
    },
    [pointer],
  );

  const onPointerUp = useCallback(
    (event: React.PointerEvent<HTMLElement>) => end("up", event),
    [end],
  );
  const onPointerCancel = useCallback(
    (event: React.PointerEvent<HTMLElement>) => end("cancel", event),
    [end],
  );

  const onKeyDown = useCallback(
    (event: React.KeyboardEvent<HTMLElement>) => {
      if (!armed || event.altKey) return false;
      const command = event.metaKey || event.ctrlKey;
      if (command && event.key.toLowerCase() === "v") {
        event.preventDefault();
        void readText()
          .then((text) => {
            if (text) {
              flush();
              push({ kind: "text", text: text.slice(0, MAX_TEXT_LEN) });
            }
          })
          .catch(failed);
        return true;
      }
      if (command) return false;

      if (event.key === "Backspace") {
        event.preventDefault();
        if (buffer.current.length > 0) {
          buffer.current = buffer.current.slice(0, -1);
          setPending(buffer.current.length);
          return true;
        }
        key("DEL");
        return true;
      }
      const named = NAMED_KEYS[event.key];
      if (named) {
        event.preventDefault();
        key(named);
        return true;
      }
      // A single printable character. Tab and other named keys stay with the
      // app, so the keyboard can always leave the device.
      if ([...event.key].length !== 1) return false;
      event.preventDefault();
      type(event.key);
      return true;
    },
    [armed, failed, flush, key, push, type],
  );

  return {
    onPointerDown,
    onPointerMove,
    onPointerUp,
    onPointerCancel,
    onKeyDown,
    pending,
    push,
  };
}

/** Send one queued step to the device, and to its sync group when it leads one. */
function sendStep(
  deviceId: string,
  step: InputStep,
  syncGroupId: string | null,
): Promise<InputOutcome | null> {
  switch (step.kind) {
    case "pointer":
      return invoke<InputOutcome>("send_pointer", {
        deviceId,
        phase: step.phase,
        at: step.at,
        finger: step.finger ?? 0,
        syncGroupId: step.sync ? syncGroupId : null,
      });
    case "scroll": {
      const { tile } = step.at;
      const to: TilePoint = {
        ...step.at,
        x: clampInto(step.at.x - step.dx, tile.width),
        y: clampInto(step.at.y - step.dy, tile.height),
      };
      return invoke<InputOutcome>("send_scroll", {
        deviceId,
        from: step.at,
        to,
      });
    }
    case "key":
      return invoke<InputOutcome>("send_key", {
        deviceId,
        key: step.key,
        times: step.times,
        syncGroupId,
      });
    case "text":
      return invoke<InputOutcome>("send_text", {
        deviceId,
        text: step.text,
        syncGroupId,
      });
    case "gesture": {
      const moved = Math.hypot(
        step.to.x - step.from.x,
        step.to.y - step.from.y,
      );
      if (moved < TAP_SLOP_PX) {
        return invoke<InputOutcome>("send_touch", {
          deviceId,
          at: step.from,
          holdMs: step.ms,
          syncGroupId,
        });
      }
      return invoke<InputOutcome>("send_swipe", {
        deviceId,
        from: step.from,
        to: step.to,
        durationMs: step.ms,
        syncGroupId,
      });
    }
  }
}
