"use client";

import { useEffect, useRef, useState } from "react";

import { POLL_MS } from "@/components/routes/store";
import { useMotionReduced } from "@/hooks/use-motion-preference";
import { formatBytes } from "@/lib/format";

/**
 * A byte count that moves from the last reading to the new one over the time
 * between two polls, so it counts up evenly instead of jumping. Under reduced
 * motion, or when the count goes down (a new route), it jumps.
 */
export function CountedBytes({ value }: { value: number }) {
  const reduced = useMotionReduced();
  const [shown, setShown] = useState(value);
  const from = useRef(value);
  useEffect(() => {
    const start = from.current;
    if (reduced || value <= start) {
      from.current = value;
      setShown(value);
      return;
    }
    const began = performance.now();
    let frame = 0;
    const step = (now: number) => {
      const done = Math.min(1, (now - began) / POLL_MS);
      const next = Math.round(start + (value - start) * done);
      from.current = next;
      setShown(next);
      if (done < 1) frame = requestAnimationFrame(step);
    };
    frame = requestAnimationFrame(step);
    return () => cancelAnimationFrame(frame);
  }, [value, reduced]);
  return <>{formatBytes(shown)}</>;
}
