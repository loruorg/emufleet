"use client";

import type { CSSProperties } from "react";

import { cn } from "@/lib/utils";

/**
 * The drawings the device sections are built around. Each one is driven only
 * by the numbers it is given, and each fill travels by a clip inset in CSS
 * (`.dev-*` in `sections.css`), so the caps stay round for the whole run and
 * the resting style is always the finished figure.
 */

function percent(value: number, of: number): number {
  if (!Number.isFinite(value) || !Number.isFinite(of) || of <= 0) return 0;
  return Math.max(0, Math.min(100, (value / of) * 100));
}

function pct(value: number): string {
  return `${value.toFixed(2)}%`;
}

/* -------------------------------------------------------------------------
 * The RAM rail
 * ---------------------------------------------------------------------- */

/**
 * What you asked for against what the emulator will run with.
 *
 * The fill is the effective RAM. The hatched start of the rail is the floor for
 * this API level: a value inside it cannot be honoured. The tick is what was
 * typed, and it only appears when the two disagree, so the gap between the
 * tick and the end of the fill IS the clamp, visible while typing.
 */
export function RamRail({
  requestedMb,
  effectiveMb,
  floorMb,
  scaleMb,
  askedLabel,
  floorLabel,
}: {
  requestedMb: number;
  effectiveMb: number;
  floorMb: number;
  scaleMb: number;
  askedLabel: string;
  floorLabel: string;
}) {
  const clamped = Math.round(requestedMb) !== Math.round(effectiveMb);

  return (
    <div className="flex w-full min-w-0 flex-col gap-2">
      <div
        aria-hidden="true"
        className="relative w-full py-[5px]"
        style={
          {
            "--fill": pct(percent(effectiveMb, scaleMb)),
            "--floor": pct(percent(floorMb, scaleMb)),
            "--at": pct(percent(requestedMb, scaleMb)),
          } as CSSProperties
        }
      >
        <span className="dev-rail">
          <span className="dev-rail-fill" />
          <span className="dev-rail-floor" />
        </span>
        {clamped ? (
          <span className="dev-asked">
            <span className="dev-asked-mark" />
          </span>
        ) : null}
      </div>
      <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1">
        <span className="flex flex-wrap items-center gap-x-4 gap-y-1">
          <span className="text-muted flex items-center gap-1.5 text-xs">
            <span aria-hidden="true" className="dev-swatch-floor" />
            {floorLabel}
          </span>
          {clamped ? (
            <span className="text-muted flex items-center gap-1.5 text-xs">
              <span
                aria-hidden="true"
                className="bg-ink h-3 w-0.5 rounded-full"
              />
              {askedLabel}
            </span>
          ) : null}
        </span>
        <span className="font-data text-faint text-xs">{scaleMb} MB</span>
      </div>
    </div>
  );
}

/**
 * A stable scale for the rail, so the drawing does not rescale on every
 * keystroke. Quantised to powers of two above 1 GB.
 */
export function ramScale(floorMb: number, ...values: number[]): number {
  const needed = Math.max(floorMb * 1.7, 4096, ...values.map((v) => v * 1.2));
  const steps = Math.ceil(Math.log2(Math.max(needed, 1024) / 1024));
  return 1024 * 2 ** Math.max(steps, 2);
}

/* -------------------------------------------------------------------------
 * The partition figure
 * ---------------------------------------------------------------------- */

/**
 * What the data partition is now, and what it becomes.
 *
 * Both bars are drawn at ONE fixed bytes-per-pixel held for the life of the
 * device, so the partition that exists keeps exactly the same width in both
 * rows, and the growth is the region that extends past it. Under the second
 * bar a dimension line with end ticks measures the growth itself.
 */
export function PartitionFigure({
  currentBytes,
  targetBytes,
  scaleBytes,
  nowLabel,
  afterLabel,
  nowValue,
  afterValue,
  growthValue,
}: {
  currentBytes: number;
  targetBytes: number;
  scaleBytes: number;
  nowLabel: string;
  afterLabel: string;
  nowValue: string;
  afterValue: string;
  /** The size of the growth, written on the dimension line. */
  growthValue: string;
}) {
  const now = percent(currentBytes, scaleBytes);
  const after = Math.max(now, percent(targetBytes, scaleBytes));
  const grows = after - now > 0.05;

  const vars = {
    "--now": pct(now),
    "--to": pct(after),
    "--span": pct(after - now),
    "--mid": pct(now + (after - now) / 2),
  } as CSSProperties;

  return (
    <div
      className="grid w-full min-w-0 grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-3 gap-y-2.5"
      style={vars}
    >
      <span className="text-muted text-xs">{nowLabel}</span>
      <span aria-hidden="true" className="dev-part">
        <span className="dev-part-now" />
      </span>
      <span className="font-data text-ink justify-self-end text-xs">
        {nowValue}
      </span>

      <span className="text-muted text-xs">{afterLabel}</span>
      <span aria-hidden="true" className="dev-part">
        <span className="dev-part-now" />
        <span className="dev-part-add" />
      </span>
      <span className="font-data text-ink justify-self-end text-xs">
        {afterValue}
      </span>

      <span aria-hidden="true" />
      <span className="relative block h-8" aria-hidden={!grows}>
        {grows ? (
          <>
            <span className="dev-dim" />
            <span className="dev-dim-label font-data text-ink text-xs">
              +{growthValue}
            </span>
          </>
        ) : null}
      </span>
      <span aria-hidden="true" />
    </div>
  );
}

/* -------------------------------------------------------------------------
 * The resize sequence
 * ---------------------------------------------------------------------- */

export interface SequenceStep {
  id: string;
  label: string;
  /** Passed. Fills the segment. */
  done: boolean;
  /** In flight right now. Sweeps. */
  running: boolean;
}

/**
 * A growth that keeps data is three operations with a reboot in the middle, so
 * this shows the position in that sequence: one band split into a segment per
 * step, each filling as it passes, its name on the same grid underneath.
 */
export function Sequence({
  steps,
  label,
}: {
  steps: SequenceStep[];
  label: string;
}) {
  const columns = `repeat(${steps.length}, minmax(0, 1fr))`;
  const passed = steps.filter((step) => step.done).length;

  return (
    <div
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={steps.length}
      aria-valuenow={passed}
      className="flex flex-col gap-2"
    >
      <div className="grid gap-1" style={{ gridTemplateColumns: columns }}>
        {steps.map((step, index) => (
          <span
            key={step.id}
            className="dev-step"
            data-done={step.done}
            style={{ "--i": index } as CSSProperties}
          >
            <span className="dev-step-fill" />
            {step.running && !step.done ? (
              <span className="sweep bg-ink absolute inset-y-0 left-0 block rounded-full" />
            ) : null}
          </span>
        ))}
      </div>
      <ul className="grid gap-1" style={{ gridTemplateColumns: columns }}>
        {steps.map((step) => (
          <li
            key={step.id}
            className={cn(
              "flex min-w-0 items-baseline gap-1.5 text-xs",
              step.done || step.running ? "text-ink" : "text-muted",
            )}
          >
            <span className="truncate">{step.label}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}
