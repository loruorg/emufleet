"use client";

import { firstLetter } from "@/components/compat/grid-model";
import { cn } from "@/lib/utils";

/**
 * An app's own icon, as Android draws it. Without one, the first letter of
 * the name stands on a neutral tile. The name is always next to it, so the
 * picture itself says nothing to a screen reader.
 */
export function AppIcon({
  name,
  icon,
  className,
}: {
  name: string;
  icon: string | null;
  className?: string;
}) {
  if (icon) {
    return (
      <img
        src={icon}
        alt=""
        draggable={false}
        className={cn("app-icon object-cover", className)}
      />
    );
  }
  return (
    <span
      aria-hidden="true"
      className={cn("app-icon app-letter lip block", className)}
    >
      <svg viewBox="0 0 60 60" aria-hidden="true" className="size-full">
        <text
          x="30"
          y="40"
          textAnchor="middle"
          fontSize="28"
          fill="currentColor"
          className="font-display text-ink"
        >
          {firstLetter(name)}
        </text>
      </svg>
    </span>
  );
}

/** The empty place where an app will be: dashed, as everything absent. */
export function EmptyIcon({
  className,
  children,
}: {
  className?: string;
  children?: React.ReactNode;
}) {
  return (
    <span
      aria-hidden="true"
      className={cn(
        "app-icon text-muted relative grid place-items-center",
        className,
      )}
    >
      <svg
        viewBox="0 0 60 60"
        aria-hidden="true"
        className="absolute inset-0 size-full"
      >
        <rect
          x="1"
          y="1"
          width="58"
          height="58"
          rx="14"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.5"
          strokeDasharray="4.5 4"
          vectorEffect="non-scaling-stroke"
        />
      </svg>
      {children}
    </span>
  );
}

/** The quiet ring around an icon while its app starts, closes or arrives. */
export function BusyRing() {
  return (
    <svg
      viewBox="0 0 60 60"
      aria-hidden="true"
      className="app-ring text-ink absolute inset-0 size-full"
    >
      <circle
        cx="30"
        cy="30"
        r="28.5"
        fill="none"
        stroke="var(--track)"
        strokeWidth="2"
      />
      <circle
        cx="30"
        cy="30"
        r="28.5"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
        strokeLinecap="round"
        strokeDasharray="46 134"
        className="app-ring-arc"
      />
    </svg>
  );
}

const ARC = 2 * Math.PI * 28.5;

/** The same ring as a meter, 0 to 1. */
export function ProgressRing({ value }: { value: number }) {
  return (
    <svg
      viewBox="0 0 60 60"
      aria-hidden="true"
      className="text-ink absolute inset-0 size-full -rotate-90"
    >
      <circle
        cx="30"
        cy="30"
        r="28.5"
        fill="none"
        stroke="var(--track)"
        strokeWidth="2"
      />
      <circle
        cx="30"
        cy="30"
        r="28.5"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
        strokeLinecap="round"
        strokeDasharray={`${ARC * Math.min(1, Math.max(0.02, value))} ${ARC}`}
      />
    </svg>
  );
}
