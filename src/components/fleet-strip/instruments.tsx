"use client";

import { barrierTone } from "@/components/fleet-strip/barriers";
import { useMotionScale } from "@/lib/motion";
import type { DeviceStatus } from "@/types/device";

/* -------------------------------------------------------------------------
 * The boot ladder
 * ---------------------------------------------------------------------- */

/** One rung per barrier. 6px tall, 3px apart, fully rounded. */
const LADDER_SEGMENT = 6;
const LADDER_GAP = 3;
const LADDER_HEIGHT = LADDER_SEGMENT * 4 + LADDER_GAP * 3;

/**
 * The four boot barriers as four stacked rungs, each filling left to right as
 * its barrier passes, bottom rung first, so a boot reads as a climb: adb
 * transport at the base, package manager at the top.
 *
 * The fill is a rounded `clip-path: inset()`, never `scaleX`, so the caps keep
 * their shape for the whole fill. A crossed rung wears the running tone on
 * every device; the stalled rung pulses in the error tone.
 */
export function BootLadder({
  passed,
  stalled,
  status,
  width,
}: {
  /** Passed state per barrier, ladder order: transport first. */
  passed: boolean[];
  /** Index of the barrier the backend says is stuck, or -1. */
  stalled: number;
  /** The device's own status, which decides what an uncrossed rung looks like. */
  status: DeviceStatus;
  width: number;
}) {
  const scale = useMotionScale();

  return (
    <div
      className="flex flex-col-reverse justify-end"
      style={{ gap: LADDER_GAP, width, height: LADDER_HEIGHT }}
    >
      {passed.map((isPassed, index) => (
        <div
          // The ladder is a fixed four-rung scale, so index IS the identity.
          key={index}
          className="relative overflow-hidden rounded-full"
          style={{ height: LADDER_SEGMENT, background: "var(--track)" }}
        >
          <span
            className="absolute inset-0 rounded-full"
            style={{
              background: barrierTone({
                passed: isPassed,
                stalled: index === stalled,
                status,
              }),
              clipPath: isPassed
                ? "inset(0 0 0 0 round 9999px)"
                : "inset(0 100% 0 0 round 9999px)",
              transition:
                scale === 0
                  ? "none"
                  : `clip-path var(--dur-fill) var(--ease-out) ${index * 50}ms`,
            }}
          />
          {index === stalled ? (
            <span
              className="stalled absolute inset-0 rounded-full"
              style={{ background: "var(--error)" }}
            />
          ) : null}
        </div>
      ))}
    </div>
  );
}
