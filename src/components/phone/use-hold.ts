"use client";

import { type PointerEvent, useEffect, useRef } from "react";

/** How long a finger rests on a tile before its sheet opens. */
const HOLD_MS = 450;
/** A finger that moves this far scrolls, it does not hold. */
const HOLD_SLOP_PX = 8;

/** Press and hold, without the tap that a release would make. */
export function useHold(onHold: () => void) {
  const timer = useRef(0);
  const from = useRef({ x: 0, y: 0 });
  const held = useRef(false);

  const stop = () => window.clearTimeout(timer.current);
  useEffect(() => () => window.clearTimeout(timer.current), []);

  return {
    onPointerDown: (event: PointerEvent) => {
      held.current = false;
      if (event.button !== 0) return;
      from.current = { x: event.clientX, y: event.clientY };
      stop();
      timer.current = window.setTimeout(() => {
        held.current = true;
        onHold();
      }, HOLD_MS);
    },
    onPointerMove: (event: PointerEvent) => {
      const dx = event.clientX - from.current.x;
      const dy = event.clientY - from.current.y;
      if (Math.hypot(dx, dy) > HOLD_SLOP_PX) stop();
    },
    onPointerUp: stop,
    onPointerLeave: stop,
    onPointerCancel: stop,
    /** True for the click that ends a hold. */
    swallow: () => {
      stop();
      const was = held.current;
      held.current = false;
      return was;
    },
  };
}
