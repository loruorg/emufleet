"use client";

/**
 * The four states a surface is never allowed to skip, and the small controls
 * that go with them. ONE treatment each, for the whole app.
 *
 * Nine surfaces were built in parallel on top of the same shell and each grew
 * its own kit: five ways to say "loading", five to say "that failed", seven to
 * say "there is nothing here". Side by side in one scrolling inspector column
 * that reads as a page assembled from other people's components, which is the
 * loudest failure there is. Everything below is the single source; a surface's
 * local `parts` file re-exports from here under whatever name its call sites
 * already use.
 *
 * Two rules hold throughout:
 * - The text is present at every frame. Only the sweep moves, so none of these
 *   can become a blank panel if Motion never runs.
 * - Nothing lights up from inside. A failure is ink, never a tinted box.
 */

import { motion } from "motion/react";

import { Icon, type IconName } from "@/components/icons";
import { Button } from "@/components/ui/button";
import { DURATION, EASE, useChangeFlash, useMotionScale } from "@/lib/motion";
import { cn } from "@/lib/utils";

/* -------------------------------------------------------------------------
 * Notes
 * ---------------------------------------------------------------------- */

/** The three roles a note can carry, or any CSS colour for a status tone. */
export type NoteTone = "muted" | "ink" | "error" | (string & {});

function inkFor(tone: NoteTone | undefined): string {
  switch (tone) {
    case undefined:
    case "muted":
      return "var(--muted)";
    case "ink":
      return "var(--ink)";
    case "error":
      return "var(--error-ink)";
    default:
      return tone;
  }
}

/**
 * A quiet explanatory line: the sentence under a control that says what it will
 * do, or why it cannot. `text-xs` everywhere, so two sections never disagree
 * about how big a note is.
 *
 * A note whose sentence CHANGES holds the ink tone for a beat, because a new
 * reason is news. Colour only: no glow, no size change, and the text is fully
 * readable at every frame.
 */
export function Note({
  children,
  tone,
  className,
}: {
  children: React.ReactNode;
  tone?: NoteTone;
  className?: string;
}) {
  const fresh = useChangeFlash(typeof children === "string" ? children : null);
  return (
    <p
      className={cn("text-xs text-pretty transition-colors", className)}
      style={{
        color: tone ? inkFor(tone) : fresh ? "var(--ink)" : "var(--muted)",
        transitionDuration: `${DURATION.state}s`,
      }}
    >
      {children}
    </p>
  );
}

/**
 * Nothing to show, said plainly. The one empty state. An open ring marks it,
 * the same form the fleet uses for "nothing running".
 */
export function Empty({
  children,
  hint,
}: {
  children: React.ReactNode;
  hint?: React.ReactNode;
}) {
  return (
    <div className="flex items-start gap-2.5 py-1">
      <svg
        viewBox="0 0 14 14"
        aria-hidden="true"
        className="text-faint mt-0.5 size-3.5 shrink-0"
      >
        <circle
          cx="7"
          cy="7"
          r="5.25"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.5"
        />
      </svg>
      <div className="flex min-w-0 flex-col gap-1">
        <p className="text-muted text-sm text-pretty">{children}</p>
        {hint ? <p className="text-faint text-xs text-pretty">{hint}</p> : null}
      </div>
    </div>
  );
}

/* -------------------------------------------------------------------------
 * Waiting
 * ---------------------------------------------------------------------- */

/**
 * A bare indeterminate track. Square-capped on purpose: the sweep travels
 * inside a real track of full length, so the caps never change shape mid-run.
 */
export function Sweep({ width }: { width?: number }) {
  return (
    <span
      aria-hidden="true"
      className="bg-track relative block h-1 shrink-0 overflow-hidden rounded-full"
      style={{ width: width ?? "100%" }}
    >
      <span
        className="sweep absolute inset-y-0 left-0 block rounded-full"
        style={{ background: "var(--muted)" }}
      />
    </span>
  );
}

/**
 * A read in progress, with the reason. The label is on screen at every frame;
 * only the sweep moves.
 */
export function Waiting({ children }: { children: React.ReactNode }) {
  return (
    <div className="flex items-center gap-3 py-1" aria-live="polite">
      <Sweep width={56} />
      <span className="text-muted text-sm">{children}</span>
    </div>
  );
}

/* -------------------------------------------------------------------------
 * Failure
 * ---------------------------------------------------------------------- */

/**
 * A read or a write that failed.
 *
 * `title` names what failed, `detail` is the backend's own sentence shown
 * verbatim, and there is always a way out. A bare "something went wrong" is not
 * reachable from here.
 */
export function Failure({
  title,
  detail,
  action,
  onAction,
}: {
  title: string;
  detail?: string | null;
  action?: string;
  onAction?: () => void;
}) {
  return (
    <div role="alert" className="flex items-start gap-2.5 py-1">
      {/* A struck ring: the fleet's own mark for "failed". Form, not hue. */}
      <svg
        viewBox="0 0 14 14"
        aria-hidden="true"
        className="mt-0.5 size-3.5 shrink-0"
        style={{ color: "var(--error-ink)" }}
      >
        <circle
          cx="7"
          cy="7"
          r="5.25"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.5"
        />
        <path d="M3.4 10.6 10.6 3.4" stroke="currentColor" strokeWidth="1.5" />
      </svg>
      <div className="flex min-w-0 flex-col items-start gap-1">
        <p
          className="text-sm font-medium text-pretty"
          style={{ color: "var(--error-ink)" }}
        >
          {title}
        </p>
        {detail ? (
          <p className="text-muted max-w-[70ch] text-xs break-words text-pretty">
            {detail}
          </p>
        ) : null}
        {action && onAction ? (
          <Button
            size="sm"
            variant="soft"
            className="mt-1.5"
            onClick={onAction}
          >
            {action}
          </Button>
        ) : null}
      </div>
    </div>
  );
}

/* -------------------------------------------------------------------------
 * Progress
 * ---------------------------------------------------------------------- */

/**
 * A determinate bar; `null` makes it indeterminate.
 *
 * The fill animates a clip inset, never `scaleX` — scaling a shape with caps
 * flips them from square to round halfway through, which is the classic botched
 * fill. This fills the FULL track and the caps never move.
 */
export function Meter({
  value,
  tone = "var(--ink)",
  height = 3,
  label,
}: {
  /** 0…1, or `null` for "running, length unknown". */
  value: number | null;
  tone?: string;
  height?: number;
  label?: string;
}) {
  const scale = useMotionScale();
  const clamped = value === null ? 0 : value < 0 ? 0 : value > 1 ? 1 : value;

  return (
    <span
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={value === null ? undefined : Math.round(clamped * 100)}
      className="bg-track relative block w-full overflow-hidden rounded-full"
      style={{ height }}
    >
      {value === null ? (
        <span
          className="sweep block h-full rounded-full"
          style={{ background: tone }}
        />
      ) : (
        <motion.span
          className="absolute inset-0 block"
          style={{ background: tone }}
          initial={false}
          animate={{ clipPath: `inset(0 ${(1 - clamped) * 100}% 0 0)` }}
          transition={{
            duration: scale === 0 ? 0.001 : DURATION.fill,
            ease: [...EASE.out] as [number, number, number, number],
          }}
        />
      )}
    </span>
  );
}

/* -------------------------------------------------------------------------
 * Small controls
 * ---------------------------------------------------------------------- */

/**
 * A text action that carries no surface until you touch it. The secondary
 * action everywhere: a retry, a reset, a "forget this".
 */
export function QuietAction({
  children,
  onClick,
  disabled,
  tone,
  type = "button",
  title,
  className,
}: {
  children: React.ReactNode;
  onClick?: () => void;
  disabled?: boolean;
  tone?: "default" | "danger";
  type?: "button" | "submit";
  title?: string;
  className?: string;
}) {
  return (
    <Button
      type={type === "submit" ? "submit" : "button"}
      size="sm"
      variant={tone === "danger" ? "danger" : "quiet"}
      onClick={onClick}
      disabled={disabled}
      title={title}
      className={className}
    >
      {children}
    </Button>
  );
}

/**
 * A bare mark as a control. No tile at rest: the 36px round hit area shows
 * only as a tonal step under a finger or a pointer.
 */
export function IconAction({
  icon,
  label,
  onClick,
  disabled,
  danger,
  active,
  className,
}: {
  icon: IconName;
  /** Both the tooltip and the accessible name. Always a whole phrase. */
  label: string;
  onClick: () => void;
  disabled?: boolean;
  danger?: boolean;
  active?: boolean;
  className?: string;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      title={label}
      aria-label={label}
      // Inverts on hover, exactly like `Button variant="danger"`. See the
      // `[data-destructive]` block in `globals.css`.
      data-destructive={danger ? "" : undefined}
      className={cn(
        "pill flex size-9 shrink-0 cursor-pointer items-center justify-center rounded-full outline-none",
        "disabled:pointer-events-none disabled:opacity-(--disabled)",
        danger
          ? "text-muted"
          : active
            ? "bg-raised text-ink"
            : "text-muted hover:bg-raised hover:text-ink",
        className,
      )}
    >
      <Icon name={icon} className="size-4" />
    </button>
  );
}
