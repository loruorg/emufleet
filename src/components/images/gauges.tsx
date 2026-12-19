"use client";

import { motion } from "motion/react";

import { formatBytes, formatElapsed, formatRate, NO_VALUE } from "@/lib/format";
import {
  clamp01,
  DURATION,
  useAnimatedNumber,
  useChangeFlash,
  useClipFill,
} from "@/lib/motion";
import { cn } from "@/lib/utils";

/**
 * The instruments this surface reads by.
 *
 * They are drawn in the same construction as the fleet strip — a 45° chamfer,
 * fills that animate a clip rather than a scale so the caps never flip shape,
 * ground tones that rank instead of shout — because a download is the same kind
 * of thing as a boot: a sequence of barriers with live data behind it.
 */

/* -------------------------------------------------------------------------
 * The plan bar
 * ---------------------------------------------------------------------- */

export interface PlanSegmentSpec {
  id: string;
  /** Share of the whole plan, by bytes. Equal shares until totals are known. */
  share: number;
  /** 0…1 transferred. */
  progress: number;
  /** True while this package is the one that broke. */
  failed?: boolean;
  label: string;
}

/**
 * The download plan as one continuous instrument: a segment per package, each
 * as wide as its share of the total bytes, each filling left to right.
 *
 * The whole band is a single object — the first segment's leading corner cuts
 * in on a diagonal and the last one's trailing corner kicks back out, the same
 * silhouette the fleet bracket uses — so the eye reads a plan rather than a row
 * of unrelated bars.
 */
export function PlanBar({
  segments,
  className,
}: {
  segments: PlanSegmentSpec[];
  className?: string;
}) {
  if (segments.length === 0) return null;
  return (
    <div className={cn("flex h-[10px] w-full gap-[2px]", className)}>
      {segments.map((segment, index) => (
        <PlanSegment
          key={segment.id}
          segment={segment}
          first={index === 0}
          last={index === segments.length - 1}
        />
      ))}
    </div>
  );
}

const CUT = 4;

/** Cut in on a diagonal at the head, kick back out at the tail. */
function cutPath(first: boolean, last: boolean): string {
  const points = [
    first ? `${CUT}px 0` : "0 0",
    "100% 0",
    ...(last
      ? [`100% calc(100% - ${CUT}px)`, `calc(100% - ${CUT}px) 100%`]
      : ["100% 100%"]),
    "0 100%",
    ...(first ? [`0 ${CUT}px`] : []),
  ];
  return `polygon(${points.join(", ")})`;
}

function PlanSegment({
  segment,
  first,
  last,
}: {
  segment: PlanSegmentSpec;
  first: boolean;
  last: boolean;
}) {
  const fill = useClipFill(clamp01(segment.progress), "right");

  return (
    <div
      title={segment.label}
      className="relative min-w-[10px] overflow-hidden"
      style={{
        flexGrow: Math.max(segment.share, 0.04),
        flexBasis: 0,
        background: "var(--track)",
        clipPath: cutPath(first, last),
      }}
    >
      <motion.span
        aria-hidden="true"
        className="absolute inset-0 block"
        // A broken segment is HATCHED, not recoloured. `--error` and `--ink`
        // are the same value in a monochrome ramp, so a solid fill in either
        // one is the same bar; the diagonal rule lets the track show through
        // and the segment reads as "this part did not land" from across the
        // room. The stripe angle is the house 45°, the same cut every chamfer
        // in this app is drawn on.
        style={{
          background: segment.failed
            ? "repeating-linear-gradient(45deg, var(--error) 0 1.5px, transparent 1.5px 4px)"
            : "var(--ink)",
          clipPath: fill,
        }}
      />
    </div>
  );
}

/* -------------------------------------------------------------------------
 * Live readouts
 * ---------------------------------------------------------------------- */

/**
 * A byte count that counts rather than jumps, and warms for a beat every time
 * a new sample lands. The colour IS the information: ink means bytes are
 * arriving right now, muted means the number is holding still.
 */
export function LiveBytes({
  value,
  total,
  className,
}: {
  value: number;
  total?: number | null;
  className?: string;
}) {
  const text = useAnimatedNumber(value, { duration: DURATION.layout });
  const fresh = useChangeFlash(value, 700);

  return (
    <span
      className={cn(
        "font-data tabular-nums transition-colors duration-200",
        fresh ? "text-ink" : "text-muted",
        className,
      )}
    >
      {formatBytes(Number(text))}
      {total !== null && total !== undefined ? (
        <span className="text-muted">{` / ${formatBytes(total)}`}</span>
      ) : null}
    </span>
  );
}

/** A transfer rate. Shows an em dash rather than inventing a number. */
export function LiveRate({
  value,
  className,
}: {
  value: number | null;
  className?: string;
}) {
  const text = useAnimatedNumber(value ?? 0, { duration: DURATION.layout });
  return (
    <span className={cn("font-data text-muted tabular-nums", className)}>
      {value === null ? NO_VALUE : formatRate(Number(text))}
    </span>
  );
}

/** Time remaining. Absent until a rate has actually been measured. */
export function LiveEta({
  ms,
  suffix,
  className,
}: {
  ms: number | null;
  suffix: string;
  className?: string;
}) {
  return (
    <span className={cn("font-data text-muted tabular-nums", className)}>
      {ms === null ? NO_VALUE : `${formatElapsed(ms)} ${suffix}`}
    </span>
  );
}
