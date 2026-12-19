"use client";

import { useId } from "react";

import { type InstallJob, jobFraction } from "@/hooks/download-store";
import { cn } from "@/lib/utils";
import type { SystemImage } from "@/types/sdk";

/**
 * A system image as a technical drawing: an isometric package.
 *
 * Every mark is driven by the install it shows. The outline is drawn in ink as
 * bytes land; verifying adds a dimension line under it; extracting lifts the
 * image (a device slab) out of the package; finishing seats the slab and ticks
 * it. A failure strikes the drawing where it stopped, a queued or cancelled
 * one stays a dashed blueprint.
 *
 * Every stroke rests fully drawn. The one-shot marks run CSS animations whose
 * `from` frame is the only hidden state, and the outline moves on a CSS
 * transition, so a stalled frame loop still shows the true drawing.
 */

export type DrawingPhase =
  | "blueprint"
  | "unsupported"
  | "queued"
  | "download"
  | "verify"
  | "extract"
  | "seated"
  | "failed"
  | "cancelled";

const RANK: Record<DrawingPhase, number> = {
  blueprint: 0,
  unsupported: 0,
  queued: 0,
  cancelled: 0,
  failed: 0,
  download: 1,
  verify: 2,
  extract: 3,
  seated: 4,
};

/* The package, in a 64-unit box. T = top face, B = base. */
const T0 = "32 10";
const T1 = "49 19";
const T2 = "32 28";
const T3 = "15 19";
const B1 = "49 39";
const B2 = "32 48";
const B3 = "15 39";

const WHOLE = `M${T0}L${T1}L${B1}L${B2}L${B3}L${T3}ZM${T3}L${T2}L${T1}M${T2}L${B2}`;
/** One pen stroke over the top, the front edge and the right face. */
const PEN_A = `M${T1}L${T0}L${T3}L${T2}L${B2}L${B1}L${T1}L${T2}`;
/** Then the left face. */
const PEN_B = `M${B2}L${B3}L${T3}`;
const EDGE = Math.hypot(17, 9);
const LEN_A = EDGE * 4 + 20 * 2;
const LEN_B = EDGE + 20;
const SHARE_A = LEN_A / (LEN_A + LEN_B);

/** The opening of the package: the slab is drawn only above its front edges. */
const OPENING = `M0 0H64V19H49L32 28L15 19H0Z`;

export function drawingPhaseFor(job: InstallJob): DrawingPhase {
  if (job.outcome === "failed") return "failed";
  if (job.outcome === "cancelled") return "cancelled";
  if (job.outcome === "done") return "seated";
  switch (job.phase) {
    case "download":
      return "download";
    case "verify":
      return "verify";
    case "extract":
      return "extract";
    default:
      return "queued";
  }
}

/** The fraction of the outline in ink for a job. */
export function drawingFractionFor(job: InstallJob): number {
  if (job.outcome === "done") return 1;
  if (job.phase === "verify" || job.phase === "extract") return 1;
  return jobFraction(job) ?? 0;
}

/** Where a failed job broke, so the drawing keeps how far it got. */
function failedPhaseFor(job: InstallJob): DrawingPhase {
  if (job.phase === "verify" || job.phase === "extract") return job.phase;
  return "download";
}

export interface DrawingState {
  phase: DrawingPhase;
  fraction: number;
  failedAt?: DrawingPhase;
  /** True for a drawing at rest, which must not replay its entrance marks. */
  still: boolean;
}

/** The drawing for a job, live. */
export function jobDrawing(job: InstallJob): DrawingState {
  return {
    phase: drawingPhaseFor(job),
    fraction: drawingFractionFor(job),
    failedAt: failedPhaseFor(job),
    // A paused download holds its bytes and does not move.
    still: job.outcome === "paused",
  };
}

/** The drawing for an image: its job's while one runs, its own state at rest. */
export function imageDrawing(
  image: SystemImage,
  job: InstallJob | undefined,
): DrawingState {
  // A cancelled job leaves the image as it was, so the image speaks for it.
  if (job && job.outcome !== "cancelled") return jobDrawing(job);
  if (image.installed) return { phase: "seated", fraction: 1, still: true };
  if (!image.installable_here)
    return { phase: "unsupported", fraction: 0, still: true };
  return { phase: "blueprint", fraction: 0, still: true };
}

export function PackageDrawing({
  phase,
  fraction = 0,
  failedAt,
  size = 56,
  still = false,
  ground = "var(--panel)",
  className,
}: {
  phase: DrawingPhase;
  /** 0..1 of the outline in ink. Only read while downloading or failed. */
  fraction?: number;
  /** For a failure: the phase it broke on, so the drawing keeps how far it got. */
  failedAt?: DrawingPhase;
  /** Rendered size in px. Strokes stay 1.5px at every size. */
  size?: number;
  /** No entrance marks: for lists of things already at rest. */
  still?: boolean;
  /** The surface under the drawing, so the slab hides the edges behind it. */
  ground?: string;
  className?: string;
}) {
  const clip = useId();
  const unit = 64 / size;
  const stroke = 1.5 * unit;
  const reached =
    phase === "failed" ? RANK[failedAt ?? "download"] : RANK[phase];
  const ink =
    reached >= 2
      ? 1
      : phase === "download" || phase === "failed"
        ? Math.max(0, Math.min(1, fraction))
        : 0;
  const a = Math.min(1, ink / SHARE_A);
  const b = Math.max(0, (ink - SHARE_A) / (1 - SHARE_A));
  const dashed =
    phase === "queued" ||
    phase === "cancelled" ||
    phase === "unsupported" ||
    (phase === "failed" && ink === 0);
  const animate = !still;

  return (
    <svg
      viewBox="0 0 64 64"
      width={size}
      height={size}
      aria-hidden="true"
      focusable="false"
      className={cn("shrink-0 overflow-visible", className)}
      fill="none"
      strokeLinecap="round"
      strokeLinejoin="round"
      strokeWidth={stroke}
    >
      <defs>
        <clipPath id={clip}>
          <path d={OPENING} />
        </clipPath>
      </defs>

      {/* The blueprint every state is drawn over. */}
      <path
        d={WHOLE}
        stroke={phase === "seated" ? "var(--ink)" : "var(--track)"}
        strokeDasharray={dashed ? `${2.5 * unit} ${2.5 * unit}` : undefined}
      />

      {phase === "seated" ? null : (
        <>
          <path
            d={PEN_A}
            stroke="var(--ink)"
            pathLength={1}
            strokeDasharray="1 1"
            strokeDashoffset={1 - a}
            className={animate ? "pkg-ink" : undefined}
          />
          <path
            d={PEN_B}
            stroke="var(--ink)"
            pathLength={1}
            strokeDasharray="1 1"
            strokeDashoffset={1 - b}
            className={animate ? "pkg-ink" : undefined}
          />
        </>
      )}

      {/* Verified: the package is dimensioned, as a drawing is once measured. */}
      {reached >= 2 ? (
        <path
          d="M15 56H49M15 53v6M49 53v6"
          stroke="var(--muted)"
          strokeWidth={unit}
          pathLength={1}
          strokeDasharray="1 1"
          className={animate ? "pkg-draw" : undefined}
        />
      ) : null}

      {/* Extracting: the image rises out of the opening. Seated: it settles. */}
      {reached >= 3 ? (
        <g clipPath={`url(#${clip})`}>
          <g className={animate ? "pkg-rise" : undefined}>
            <g
              className={animate && phase === "seated" ? "pkg-seat" : undefined}
            >
              <rect
                x="26.5"
                y="2"
                width="11"
                height="17"
                rx="2.5"
                fill={ground}
                stroke="var(--ink)"
              />
              {phase === "seated" ? (
                <path
                  d="M29.2 10.4l2.1 2.1 3.6-4"
                  stroke="var(--ink)"
                  pathLength={1}
                  strokeDasharray="1 1"
                  className={animate ? "pkg-draw" : undefined}
                />
              ) : (
                <path d="M30.5 5h3" stroke="var(--ink)" />
              )}
            </g>
          </g>
        </g>
      ) : null}

      {phase === "failed" || phase === "unsupported" ? (
        <path
          d="M11 53 53 7"
          stroke={phase === "failed" ? "var(--ink)" : "var(--muted)"}
          pathLength={1}
          strokeDasharray="1 1"
          className={animate && phase === "failed" ? "pkg-draw" : undefined}
        />
      ) : null}
    </svg>
  );
}
