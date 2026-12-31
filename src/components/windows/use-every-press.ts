"use client";

import { useEffect } from "react";

/**
 * Send the `pointerdown` that the engine leaves out after a window move.
 *
 * The system takes the pointer when it moves the window, so the page never
 * gets the release. WebKit then takes the next press as a second button of
 * the same press: it sends `mousedown` and no `pointerdown`. Without this,
 * the first touch on the screen after each move is lost.
 */
export function useEveryPress() {
  useEffect(() => {
    let told = false;
    let pointerId = 1;
    const onPointerDown = (event: PointerEvent) => {
      told = true;
      pointerId = event.pointerId;
    };
    const onMouseDown = (event: MouseEvent) => {
      const known = told;
      told = false;
      // A second button while the first is held has no `pointerdown` either.
      if (known || event.button !== 0 || event.buttons !== 1) return;
      event.target?.dispatchEvent(
        new PointerEvent("pointerdown", {
          bubbles: true,
          cancelable: true,
          composed: true,
          view: window,
          pointerId,
          pointerType: "mouse",
          isPrimary: true,
          button: event.button,
          buttons: event.buttons,
          clientX: event.clientX,
          clientY: event.clientY,
          screenX: event.screenX,
          screenY: event.screenY,
          ctrlKey: event.ctrlKey,
          shiftKey: event.shiftKey,
          altKey: event.altKey,
          metaKey: event.metaKey,
        }),
      );
      told = false;
    };
    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("mousedown", onMouseDown, true);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("mousedown", onMouseDown, true);
    };
  }, []);
}
