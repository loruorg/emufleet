"use client";

import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  type ReactNode,
  type RefObject,
  useEffect,
  useRef,
  useState,
} from "react";

/** Sent on Linux, where the page does not see the mouse at the very edge. */
const RIGHT_EDGE_EVENT = "device-window-right-edge";

/** A press that moves this far, in CSS pixels, moves the window. */
const DRAG_SLOP = 6;

/** How long the strip shows when full screen starts, and after the mouse left. */
const FIRST_MS = 2000;
const LEAVE_MS = 400;
/** The mouse this close to the right edge brings the strip back. */
const REVEAL_PX = 16;
/** The strip and the room around it: the mouse in here keeps the strip. */
const KEEP_PX = 96;

/**
 * The column with the strip, right of the screen. It moves the window: a
 * press on an empty part does it at once, and a press on a button does it
 * when the pointer moves. In full screen the column slides away, and comes
 * back when the mouse goes to the right edge.
 */
export function WindowSide({
  fullScreen,
  hold,
  children,
}: {
  fullScreen: boolean;
  /** Keep the strip on screen: its menu is open. */
  hold: boolean;
  children: ReactNode;
}) {
  const side = useRef<HTMLDivElement>(null);
  const hidden = useHidden(fullScreen, hold, side);
  const press = useRef<{ x: number; y: number } | null>(null);
  const moved = useRef(false);

  const move = () => {
    press.current = null;
    moved.current = true;
    void getCurrentWindow().startDragging();
  };

  return (
    <div
      ref={side}
      role="group"
      className="device-window-side"
      data-hidden={hidden}
      // The keyboard stays with the device after a click on a button.
      onMouseDown={(event) => event.preventDefault()}
      onPointerDown={(event) => {
        moved.current = false;
        if (event.button !== 0 || fullScreen) return;
        if ((event.target as Element).closest("button")) {
          press.current = { x: event.screenX, y: event.screenY };
        } else {
          move();
        }
      }}
      onPointerMove={(event) => {
        const from = press.current;
        if (!from || event.buttons !== 1) return;
        const far = Math.hypot(event.screenX - from.x, event.screenY - from.y);
        if (far > DRAG_SLOP) move();
      }}
      // A fast drag leaves the strip before it moves on it.
      onPointerLeave={(event) => {
        if (press.current && event.buttons === 1) move();
      }}
      onPointerUp={() => {
        press.current = null;
      }}
      onClickCapture={(event) => {
        if (!moved.current) return;
        moved.current = false;
        event.preventDefault();
        event.stopPropagation();
      }}
    >
      {children}
    </div>
  );
}

/** Whether the strip is out of the way in full screen. */
function useHidden(
  fullScreen: boolean,
  hold: boolean,
  side: RefObject<HTMLDivElement | null>,
): boolean {
  const [hidden, setHidden] = useState(false);
  useEffect(() => {
    if (!fullScreen || hold) {
      setHidden(false);
      return;
    }
    let timer = 0;
    const hideAfter = (ms: number) => {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => setHidden(true), ms);
    };
    const show = () => {
      window.clearTimeout(timer);
      timer = 0;
      setHidden(false);
    };
    const onMove = (event: PointerEvent) => {
      const fromRight = window.innerWidth - event.clientX;
      if (fromRight <= REVEAL_PX) show();
      else if (fromRight > KEEP_PX) {
        if (timer === 0) hideAfter(LEAVE_MS);
      } else if (side.current?.contains(event.target as Element)) show();
    };
    hideAfter(FIRST_MS);
    window.addEventListener("pointermove", onMove);
    const unlisten = getCurrentWebviewWindow().listen(RIGHT_EDGE_EVENT, show);
    return () => {
      window.clearTimeout(timer);
      void unlisten.then((stop) => stop()).catch(() => {});
      window.removeEventListener("pointermove", onMove);
    };
  }, [fullScreen, hold, side]);
  return hidden;
}
