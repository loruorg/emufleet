"use client";

import { useEffect } from "react";

/**
 * Mark the platform on the root element, so a top bar leaves room for the
 * macOS window buttons (`--traffic` in `phone.css`).
 */
export function usePlatformMark() {
  useEffect(() => {
    const mac = /Mac/.test(navigator.userAgent);
    document.documentElement.dataset.platform = mac ? "mac" : "other";
  }, []);
}
