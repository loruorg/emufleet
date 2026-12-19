"use client";

import { MotionConfig } from "motion/react";
import { useEffect } from "react";

import { useMotionReduced } from "@/hooks/use-motion-preference";

/** One preference for Motion, CSS instruments, and hidden-window loops. */
export function MotionProvider({ children }: { children: React.ReactNode }) {
  const reduced = useMotionReduced();

  useEffect(() => {
    document.documentElement.dataset.motion = reduced ? "reduced" : "system";
  }, [reduced]);

  useEffect(() => {
    const root = document.documentElement;
    const sync = () => {
      root.dataset.windowHidden = String(document.hidden);
    };
    sync();
    document.addEventListener("visibilitychange", sync);
    return () => {
      document.removeEventListener("visibilitychange", sync);
      delete root.dataset.windowHidden;
    };
  }, []);

  return (
    <MotionConfig reducedMotion={reduced ? "always" : "never"}>
      {children}
    </MotionConfig>
  );
}
