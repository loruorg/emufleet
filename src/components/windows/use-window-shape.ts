"use client";

import { invoke } from "@tauri-apps/api/core";
import { useEffect } from "react";

/** A size that rests this long is final, also when no pointer is seen. */
const REST_MS = 400;

function fit(ratio: number) {
  void invoke("fit_device_window", { ratio }).catch((error: unknown) =>
    console.warn("window shape", error),
  );
}

/**
 * Keep the window in the shape of its screen: when the screen turns, and
 * after the user changed the size where the system does not hold the shape.
 * The size is final when the pointer is back over the window with no button
 * down. `ratio` is the width of the screen over its height, or `null` while
 * it is not known.
 */
export function useWindowShape(ratio: number | null, fullScreen: boolean) {
  useEffect(() => {
    if (ratio === null || fullScreen) return;
    fit(ratio);
    let timer = 0;
    const settle = () => {
      window.clearTimeout(timer);
      timer = 0;
      fit(ratio);
    };
    const onResize = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(settle, REST_MS);
    };
    const onPointer = (event: PointerEvent) => {
      if (timer !== 0 && event.buttons === 0) settle();
    };
    window.addEventListener("resize", onResize);
    window.addEventListener("pointermove", onPointer);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("resize", onResize);
      window.removeEventListener("pointermove", onPointer);
    };
  }, [ratio, fullScreen]);
}
