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
import { messageOf } from "@/hooks/use-fleet";
import { showErrorToast } from "@/lib/toast-utils";
import type { Device } from "@/types/device";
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
 * as one tap or swipe to every device when the pointer lifts: the backend
 * fans out whole gestures, not live pointer steps.
 */

/** How long typed characters gather before they are sent as one string. */
const FLUSH_MS = 340;
const MAX_TEXT_LEN = 4096;
/** One line of wheel scroll, in CSS pixels, for a wheel that counts lines. */
const LINE_PX = 16;
/** A synced gesture that moves less than this, in CSS pixels, is a tap. */
const TAP_SLOP_PX = 8;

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
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      const unit = event.deltaMode === 1 ? LINE_PX : 1;
      push({
        kind: "scroll",
        at: pointIn(element, event.clientX, event.clientY),
        dx: event.deltaX * unit,
        dy: event.deltaY * unit,
      });
    };
    element.addEventListener("wheel", onWheel, { passive: false });
    return () => element.removeEventListener("wheel", onWheel);
  }, [surface, armed, push]);

  const pointer = useCallback(
    (phase: PointerPhase, event: React.PointerEvent<HTMLElement>) => {
      const at = pointIn(event.currentTarget, event.clientX, event.clientY);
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
    [push],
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
