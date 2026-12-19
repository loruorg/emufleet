"use client";

import { useEffect, useState } from "react";

/**
 * In `next dev` without Tauri (a plain browser), install the fake backend in
 * `src/dev/` before the app renders. Production builds drop the branch and
 * its import, and render children at once.
 */
export function DevGate({ children }: { children: React.ReactNode }) {
  if (process.env.NODE_ENV !== "development") return <>{children}</>;
  return <DevHarness>{children}</DevHarness>;
}

function DevHarness({ children }: { children: React.ReactNode }) {
  const [ready, setReady] = useState(false);
  useEffect(() => {
    if (process.env.NODE_ENV !== "development") return;
    if ("__TAURI_INTERNALS__" in window) {
      setReady(true);
      return;
    }
    void import("@/dev/install").then(({ install }) => {
      install();
      setReady(true);
    });
  }, []);
  return ready ? children : null;
}
