"use client";

/**
 * EmuFleet's shared motion vocabulary.
 *
 * The brief is "animations everywhere", so the way this stays craft instead of
 * noise is a single rule: **the motion IS the information**. A number counts
 * because it changed. A cell flashes tonally because a new sample landed. A
 * barrier fills because it passed. Nothing here animates for decoration.
 *
 * Two guarantees this module enforces for every surface built on it:
 *
 * 1. **Content is never hidden behind an animation.** `reveal()` is the only
 *    entrance helper, and its return type forbids `opacity`, `visibility`,
 *    `display` and `clipPath` at compile time. There is no public way to reach
 *    the invisible-content bug through this API.
 * 2. **Reduced motion is honoured without anyone remembering.** Every helper
 *    reads the app and system preferences and collapses to a still or near-still
 *    state.
 */

import {
  animate,
  type MotionValue,
  type Transition,
  useMotionValue,
  useSpring,
  useTransform,
} from "motion/react";
import { useEffect, useMemo, useRef, useState } from "react";

import { useMotionReduced } from "@/hooks/use-motion-preference";

/* -------------------------------------------------------------------------
 * Durations and easings
 * ---------------------------------------------------------------------- */

/**
 * Named durations, in seconds. Exits are faster than entrances everywhere:
 * something arriving deserves a beat, something leaving does not.
 */
export const DURATION = {
  /** 120ms — press, hover, focus. A direct answer to a pointer. */
  feedback: 0.12,
  /** 80ms — the exit half of feedback. */
  feedbackOut: 0.08,
  /** 220ms — a state change: status, value, enable/disable. */
  state: 0.22,
  /** 150ms — the exit half of a state change. */
  stateOut: 0.15,
  /** 360ms — layout: a pane opening, the bracket sliding, a row reordering. */
  layout: 0.36,
  /** 240ms — the exit half of layout. */
  layoutOut: 0.24,
  /** 420ms — a barrier fill, a long trace settle. */
  fill: 0.42,
} as const;

export type DurationName = keyof typeof DURATION;

/**
 * Easings. `out` is the exponential ease-out this product arrives on; it is
 * the only curve used for anything entering.
 */
export const EASE = {
  /** cubic-bezier(0.16, 1, 0.3, 1) — arrivals. */
  out: [0.16, 1, 0.3, 1] as const,
  /** Symmetric, for a value travelling between two held states. */
  inOut: [0.65, 0, 0.35, 1] as const,
  /** Departures. */
  in: [0.55, 0, 1, 0.45] as const,
  /** Linear, for a trace that must not appear to accelerate. */
  linear: [0, 0, 1, 1] as const,
} as const;

/** The springs. `select` is what the fleet bracket and the rail spine ride. */
export const SPRING = {
  select: { type: "spring", bounce: 0, duration: DURATION.layout },
  pane: { type: "spring", bounce: 0, duration: 0.32 },
  value: { type: "spring", bounce: 0, duration: DURATION.state },
} as const satisfies Record<string, Transition>;

/** Shared `layoutId`s, so two surfaces never fight over the same indicator. */
export const LAYOUT_ID = {
  /** The bespoke bracket that marks the selected fleet column. */
  fleetBracket: "emufleet-fleet-bracket",
  /** The chamfered spine that marks the active rail item. */
  railSpine: "emufleet-rail-spine",
  /** The marker on the selected inspector section, if a surface wants one. */
  inspectorMarker: "emufleet-inspector-marker",
} as const;

/* -------------------------------------------------------------------------
 * Reduced motion
 * ---------------------------------------------------------------------- */

/**
 * `1` normally, `0` when the user asked for reduced motion.
 *
 * Multiply any distance or delay by this rather than branching. Server render
 * and the first client frame both return `1`, and the value corrects itself on
 * mount, so nothing is ever hidden while the preference is unknown.
 */
export function useMotionScale(): 0 | 1 {
  return useMotionReduced() ? 0 : 1;
}

/**
 * A transition by name, already collapsed for reduced motion.
 *
 * ```ts
 * <motion.div animate={{ y: 0 }} transition={useTransitionFor("layout")} />
 * ```
 */
export function useTransitionFor(
  name: DurationName,
  ease: keyof typeof EASE = "out",
): Transition {
  const scale = useMotionScale();
  return useMemo(
    () => ({
      duration: scale === 0 ? 0.001 : DURATION[name],
      ease: [...EASE[ease]] as [number, number, number, number],
    }),
    [name, ease, scale],
  );
}

/** A spring by name, already collapsed for reduced motion. */
export function useSpringFor(name: keyof typeof SPRING): Transition {
  const scale = useMotionScale();
  return useMemo(
    () => (scale === 0 ? { duration: 0.001 } : { ...SPRING[name] }),
    [name, scale],
  );
}

/* -------------------------------------------------------------------------
 * The safe reveal
 * ---------------------------------------------------------------------- */

/**
 * What a reveal is allowed to animate.
 *
 * `opacity`, `visibility`, `display`, `clipPath`, `scale` and `height` are
 * absent ON PURPOSE — every one of them can leave text unreadable if the
 * animation never runs. TypeScript rejects them, so the invisible-content bug
 * cannot be written through this API.
 */
/**
 * The most blur an entrance may start from, in px.
 *
 * Chosen by measurement, not taste: this app's body copy is 13px and its
 * smallest labels are 10px. At 3px and above a stranded frame is an
 * unreadable smear; at 1.5px every glyph is still identifiable. Because a
 * reveal's whole promise is that a stalled animation still leaves readable
 * content, the ceiling belongs here rather than in each caller's judgement.
 */
export const MAX_REVEAL_BLUR = 1.5;

/** Clamp a requested start blur into the readable range. */
function clampRevealBlur(blur: number | undefined): number {
  if (!blur || blur <= 0) return 0;
  return Math.min(blur, MAX_REVEAL_BLUR);
}

export interface SafeReveal {
  /** Vertical travel in px. The element is fully readable at every frame. */
  y?: number;
  /** Horizontal travel in px. */
  x?: number;
  /**
   * Blur radius in px at the start, clamped to {@link MAX_REVEAL_BLUR}.
   *
   * A stranded entrance has to stay READABLE, not merely non-blank. Measured
   * on this app's own 13px body type, 4-5px of gaussian erases the text
   * completely, so a dialog that never finishes animating becomes an
   * unreadable sheet with two indistinguishable buttons. 1.5px survives.
   */
  blur?: number;
  /** Colour to arrive from, as a CSS colour. Ends at the element's own. */
  from?: string;
}

/** The shape `reveal()` returns: `initial` and `animate` for a motion element. */
export interface RevealVariants {
  initial: { x: number; y: number; filter: string; color?: string };
  animate: { x: number; y: number; filter: string; color?: string };
}

/**
 * The ONLY entrance helper in this codebase.
 *
 * It animates from an already-visible state — a small offset, a soft blur, a
 * colour — and never from `opacity: 0`. If Motion never runs, if the tab is
 * backgrounded, if hydration hiccups, the element is still on screen and still
 * readable, because `initial` only ever contains a transform, a filter and a
 * colour.
 *
 * ```tsx
 * const r = useReveal({ y: 8 });
 * <motion.div initial={r.initial} animate={r.animate} transition={t}>…</motion.div>
 * ```
 */
export function useReveal(options: SafeReveal = {}): RevealVariants {
  const scale = useMotionScale();
  const { y = 6, x = 0, from } = options;
  const blur = clampRevealBlur(options.blur);
  return useMemo(() => {
    const initial = {
      x: x * scale,
      y: y * scale,
      filter: blur * scale > 0 ? `blur(${blur * scale}px)` : "blur(0px)",
      ...(from && scale === 1 ? { color: from } : {}),
    };
    return {
      initial,
      animate: {
        x: 0,
        y: 0,
        filter: "blur(0px)",
        ...(from && scale === 1 ? { color: "" } : {}),
      },
    };
  }, [x, y, blur, from, scale]);
}

/**
 * The non-hook form, for a variants object defined outside a component.
 * Still cannot express `opacity`.
 */
export function reveal(options: SafeReveal = {}): RevealVariants {
  const { y = 6, x = 0 } = options;
  const blur = clampRevealBlur(options.blur);
  return {
    initial: { x, y, filter: blur > 0 ? `blur(${blur}px)` : "blur(0px)" },
    animate: { x: 0, y: 0, filter: "blur(0px)" },
  };
}

/* -------------------------------------------------------------------------
 * Live data
 * ---------------------------------------------------------------------- */

/**
 * A number that counts to its new value instead of jumping.
 *
 * Returns the already-formatted string, so a caller renders `{text}` directly.
 * Under reduced motion it snaps, which is still correct output.
 *
 * ```tsx
 * const active = useAnimatedNumber(runningCount);
 * <span data-numeric>{active}</span>
 * ```
 */
export function useAnimatedNumber(
  value: number,
  options: { decimals?: number; duration?: number } = {},
): string {
  const { decimals = 0, duration = DURATION.state } = options;
  const scale = useMotionScale();
  const [text, setText] = useState(() => value.toFixed(decimals));
  const current = useRef(value);

  useEffect(() => {
    if (scale === 0) {
      current.current = value;
      setText(value.toFixed(decimals));
      return;
    }
    const controls = animate(current.current, value, {
      duration,
      ease: [...EASE.out] as [number, number, number, number],
      onUpdate: (v) => {
        current.current = v;
        setText(v.toFixed(decimals));
      },
    });
    return () => controls.stop();
  }, [value, decimals, duration, scale]);

  return text;
}

/**
 * A tonal flash when a value changes.
 *
 * Returns `true` for one `DURATION.state` window after every change. Bind it
 * to a colour or a background step — never to opacity, and never to a glow.
 *
 * ```tsx
 * const fresh = useChangeFlash(bytes);
 * <span className={fresh ? "text-ink" : "text-muted"}>…</span>
 * ```
 */
export function useChangeFlash(value: unknown, holdMs = 260): boolean {
  const [fresh, setFresh] = useState(false);
  const previous = useRef(value);

  useEffect(() => {
    // Strict Mode replays mount effects. Only a changed value is new data;
    // mounting a second time must not flash every instrument at once.
    if (Object.is(previous.current, value)) {
      setFresh(false);
      return;
    }
    previous.current = value;
    setFresh(true);
    const id = window.setTimeout(() => setFresh(false), holdMs);
    return () => window.clearTimeout(id);
  }, [value, holdMs]);

  return fresh;
}

/**
 * A ring buffer of samples for a scrolling trace.
 *
 * `arrival` is what makes a reading a NEW reading: pass the object the poll
 * delivered (an event payload, a timestamp, a counter). Without it a device
 * whose value never changes would draw a single tick forever, because the
 * effect would never re-run — which is precisely how a "live" trace ends up
 * being a still picture.
 *
 * Read `samples` oldest-first. The scroll is genuinely the arrival of new
 * readings, never a decorative loop.
 *
 * Each sample carries a monotonic `id`. Key the rendered tick on it, NOT on
 * its array index: once the buffer is full, index and length are both
 * constant, React reuses every node, and the newest tick's entrance never
 * plays again — the trace silently stops stepping in exactly the steady state
 * it is meant to describe.
 */
/** One reading in a trace. `id` is monotonic, so a tick can key on arrival. */
export interface TraceSample {
  id: number;
  value: number;
}

export function useTraceBuffer(
  latest: number | null | undefined,
  capacity = 24,
  arrival?: unknown,
): TraceSample[] {
  const [samples, setSamples] = useState<TraceSample[]>([]);
  const nextId = useRef(0);

  useEffect(() => {
    // `arrival` is read purely so it counts as an input: its identity is the
    // signal that a new reading landed, even when the value is unchanged.
    void arrival;
    if (latest === null || latest === undefined || Number.isNaN(latest)) return;
    setSamples((prev) => {
      const next = prev.length >= capacity ? prev.slice(1) : prev.slice();
      nextId.current += 1;
      next.push({ id: nextId.current, value: latest });
      return next;
    });
  }, [latest, capacity, arrival]);

  return samples;
}

/**
 * A spring-smoothed motion value, for anything driven continuously.
 * Under reduced motion the spring is bypassed and the raw value passes through.
 */
export function useSmoothValue(value: number): MotionValue<number> {
  const scale = useMotionScale();
  const raw = useMotionValue(value);
  const smooth = useSpring(raw, { bounce: 0, duration: DURATION.state });

  useEffect(() => {
    raw.set(value);
  }, [value, raw]);

  return scale === 0 ? raw : smooth;
}

/** A motion value mapped to a `clip-path: inset()` fill. Caps stay stable. */
export function useClipFill(
  progress: number,
  direction: "up" | "down" | "right" | "left" = "up",
): MotionValue<string> {
  const value = useSmoothValue(clamp01(progress));
  return useTransform(value, (p) => {
    const gone = `${((1 - p) * 100).toFixed(3)}%`;
    switch (direction) {
      case "up":
        return `inset(${gone} 0% 0% 0%)`;
      case "down":
        return `inset(0% 0% ${gone} 0%)`;
      case "right":
        return `inset(0% ${gone} 0% 0%)`;
      default:
        return `inset(0% 0% 0% ${gone})`;
    }
  });
}

/* -------------------------------------------------------------------------
 * Small helpers
 * ---------------------------------------------------------------------- */

/** Clamp to 0…1. */
export function clamp01(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return value < 0 ? 0 : Math.min(value, 1);
}

/** Stagger delay for the nth item, already collapsed for reduced motion. */
export function useStagger(index: number, step = 0.018, cap = 0.36): number {
  const scale = useMotionScale();
  return Math.min(index * step, cap) * scale;
}
