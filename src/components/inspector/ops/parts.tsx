"use client";

import { AnimatePresence, motion } from "motion/react";
import Image from "next/image";
import type * as React from "react";
import { useState } from "react";
import { DURATION, EASE } from "@/lib/motion";
import { cn } from "@/lib/utils";

/**
 * The pieces the four ops sections share: the captured picture, and the spine
 * that the checkpoint timeline and the instance lineage both hang from.
 *
 * A spine is a 1.5px line down a 44px gutter with one node per item. The node's
 * FORM is the state: a disc is real and usable, a ring is real but empty, a
 * dashed ring is planned or not on disk, a struck ring is broken. The motion is
 * in `sections.css` (ops block): the spine draws down, each item ticks in, and
 * the node that becomes the boot source gains its ring.
 */

/* -------------------------------------------------------------------------
 * The picture
 * ---------------------------------------------------------------------- */

/**
 * The one way a captured screen is shown, wherever it is shown.
 *
 * `source` is a `data:` URL the backend sent: a thumbnail, or the full picture
 * a preview read from disk. The app is a static export with no image server,
 * so this is `unoptimized` by construction. When there is no picture the frame
 * keeps its geometry and says so, rather than collapsing to a broken-image
 * glyph.
 */
export function Shot({
  source,
  alt,
  fallback,
  fit = "cover",
}: {
  source: string | null;
  alt: string;
  /** Shown in place of the picture when there is nothing to show. */
  fallback: string;
  fit?: "cover" | "contain";
}) {
  const [broken, setBroken] = useState<string | null>(null);

  if (!source || broken === source) {
    return (
      <span className="text-muted absolute inset-0 flex items-center justify-center px-2 text-center text-xs">
        {fallback}
      </span>
    );
  }

  return (
    <Image
      src={source}
      alt={alt}
      fill
      unoptimized
      sizes="240px"
      onError={() => setBroken(source)}
      className={fit === "cover" ? "object-cover" : "object-contain"}
    />
  );
}

/* -------------------------------------------------------------------------
 * The spine
 * ---------------------------------------------------------------------- */

export type NodeForm = "disc" | "ring" | "dashed" | "struck";

/**
 * One node on a spine. `marked` draws the outer ring that says "this one is
 * chosen"; it is keyed so it arrives each time the choice moves.
 */
export function Node({
  form,
  marked = false,
  fresh = false,
  large = false,
}: {
  form: NodeForm;
  marked?: boolean;
  /** Just restored or just started: the node answers once. */
  fresh?: boolean;
  large?: boolean;
}) {
  const r = large ? 5.5 : 4.5;
  return (
    <svg
      viewBox="0 0 20 20"
      width={20}
      height={20}
      aria-hidden="true"
      focusable="false"
      data-fresh={fresh || undefined}
      className="ops-node text-ink relative shrink-0 overflow-visible"
    >
      {/* The ground behind the node, so the spine stops at its edge. */}
      <circle cx="10" cy="10" r={r + 2.5} fill="var(--panel)" />
      {form === "disc" ? (
        <circle cx="10" cy="10" r={r} fill="currentColor" />
      ) : (
        <circle
          cx="10"
          cy="10"
          r={r - 0.75}
          fill="none"
          stroke="currentColor"
          strokeWidth="1.5"
          strokeDasharray={form === "dashed" ? "2.2 2" : undefined}
          opacity={form === "dashed" ? 0.7 : 1}
        />
      )}
      {form === "struck" ? (
        <path
          d={`M${10 - r - 1} ${10 + r + 1} ${10 + r + 1} ${10 - r - 1}`}
          stroke="currentColor"
          strokeWidth="1.5"
          strokeLinecap="round"
        />
      ) : null}
      {marked ? (
        <circle
          key="ring"
          cx="10"
          cy="10"
          r={r + 4}
          fill="none"
          stroke="currentColor"
          strokeWidth="1.5"
          className="ops-node-ring"
        />
      ) : null}
    </svg>
  );
}

/** A row that leaves: it slides out, then the rows below it move up. */
const ROW_EXIT = {
  x: 24,
  opacity: 0,
  transition: { duration: DURATION.stateOut, ease: [...EASE.in] },
} as const;
const ROW_MOVE = {
  layout: { duration: DURATION.layoutOut, ease: [...EASE.out] },
} as const;

/**
 * One item on a spine: the gutter with its node, then the content and its
 * controls. `index` staggers the tick-in; `planned` dashes the spine above.
 * Inside a {@link Spine}, a removed item slides out over 150ms and the items
 * below move up over 240ms; reduced motion makes both immediate.
 */
export function SpineItem({
  node,
  index,
  planned = false,
  children,
  className,
}: {
  node: React.ReactNode;
  index: number;
  planned?: boolean;
  children: React.ReactNode;
  className?: string;
}) {
  return (
    <motion.li
      layout="position"
      exit={ROW_EXIT}
      transition={ROW_MOVE}
      data-planned={planned || undefined}
      className={cn("ops-line sec-arrive", className)}
      style={{ "--i": Math.min(index, 8) } as React.CSSProperties}
    >
      <span aria-hidden="true" className="ops-gutter">
        {node}
      </span>
      <div className="flex min-w-0 flex-1 items-center gap-1 pr-2">
        {children}
      </div>
    </motion.li>
  );
}

/** The list a spine runs down. Bleeds to the card's edges, with no rule. */
export function Spine({
  label,
  children,
}: {
  label: string;
  children: React.ReactNode;
}) {
  return (
    <ol aria-label={label} className="ops-spine">
      <AnimatePresence initial={false}>{children}</AnimatePresence>
    </ol>
  );
}
