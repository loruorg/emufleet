"use client";

import { forwardRef } from "react";

import geometry from "@/components/icons/logo-geometry.json";
import { formatPercent } from "@/lib/format";

export type GlassState = "idle" | "checking" | "filling" | "ready" | "failed";

/**
 * The first device before it exists: a frame with black glass. Setup fills
 * the glass from the bottom as bytes land, with the share in the data face
 * across it; a failure strikes it. It has the shape of the device screen's
 * frame, so the hand-off can move it there.
 *
 * The fill is a scaled plane (`transform` only). The share reads on both the
 * black and the ink half because it is drawn in `difference` blend.
 */
export const DeviceGlass = forwardRef<
  HTMLDivElement,
  {
    state: GlassState;
    fraction: number;
    /** The icon of the app that opens at the end, in place of the logo. */
    icon?: string | null;
  }
>(function DeviceGlass({ state, fraction, icon = null }, ref) {
  const filled =
    state === "ready" ? 1 : state === "filling" ? Math.max(0.015, fraction) : 0;
  return (
    <div
      ref={ref}
      className="glass-frame dark bg-panel relative mx-auto rounded-[2.25rem] p-2"
      data-state={state}
      aria-hidden="true"
    >
      <div className="glass-pane bg-ground relative h-full overflow-hidden rounded-[1.75rem]">
        <span
          className="glass-fill bg-ink absolute inset-0 origin-bottom"
          style={{ transform: `scaleY(${filled})` }}
        />
        {state === "checking" ? <span className="glass-scan" /> : null}
        {icon ? (
          <img
            src={icon}
            alt=""
            className="glass-icon absolute top-1/4 left-1/2 size-14 -translate-x-1/2 -translate-y-1/2"
          />
        ) : null}
        {icon && state !== "failed" ? null : (
          <svg
            aria-hidden="true"
            viewBox={geometry.viewBox}
            className="glass-mark text-muted absolute top-1/2 left-1/2 size-10 -translate-x-1/2 -translate-y-1/2"
          >
            <path d={geometry.path} fill="currentColor" fillRule="evenodd" />
          </svg>
        )}
        {state === "filling" ? (
          <span className="glass-share font-data absolute inset-x-0 top-1/2 -translate-y-1/2 text-center text-[1.75rem] leading-none text-white">
            {formatPercent(fraction)}
          </span>
        ) : null}
        {state === "failed" ? (
          <svg
            aria-hidden="true"
            viewBox="0 0 100 100"
            preserveAspectRatio="none"
            className="text-muted absolute inset-0 size-full"
          >
            <path
              d="M18 82 82 18"
              stroke="currentColor"
              strokeWidth="1.5"
              vectorEffect="non-scaling-stroke"
              fill="none"
            />
          </svg>
        ) : null}
      </div>
    </div>
  );
});
