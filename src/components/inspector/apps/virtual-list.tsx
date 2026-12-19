"use client";

/**
 * A windowed list.
 *
 * Logcat can produce thousands of lines a second, and a device's system app
 * list is several hundred rows. Both are the same problem: only the rows in
 * view may exist in the DOM, or the surface stops being usable at exactly the
 * moment it matters.
 *
 * Rows are a FIXED height, which is what makes the maths exact — no measuring,
 * no reflow, no scroll jumping while new rows arrive at the tail.
 *
 * Nothing here animates per row. Five thousand entrances a second is a strobe,
 * not motion. What moves is the instrument around the list.
 */

import type * as React from "react";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";

export interface VirtualListProps {
  count: number;
  rowHeight: number;
  /** Viewport height in px. The list scrolls inside it. */
  height: number;
  renderRow: (index: number) => React.ReactNode;
  /** Rows rendered above and below the viewport, to cover fast scrolling. */
  overscan?: number;
  /** Keep the newest row in view. Released as soon as the user scrolls up. */
  follow?: boolean;
  /** Called with `false` the moment the user scrolls away from the tail. */
  onFollowChange?: (follow: boolean) => void;
  /**
   * How many rows have left the front of the list, over its life. When it
   * grows and the list is not following, the scroll position moves up by the
   * same rows, so the row in view stays in view.
   */
  headDropped?: number;
  /**
   * Scroll this row into view. Pass a NEW object each time you want it to
   * happen — the row index alone cannot express "jump there again".
   */
  scrollTo?: { index: number } | null;
  ariaLabel: string;
  /** `log` for a live stream; the default region role suits a plain list. */
  role?: "log";
  className?: string;
}

export function VirtualList({
  count,
  rowHeight,
  height,
  renderRow,
  overscan = 8,
  follow = false,
  onFollowChange,
  headDropped = 0,
  scrollTo = null,
  ariaLabel,
  role,
  className,
}: VirtualListProps) {
  const viewport = useRef<HTMLDivElement | null>(null);
  const [scrollTop, setScrollTop] = useState(0);
  // Set while the effect below is moving the scroll position itself, so the
  // scroll handler does not read its own write as a user gesture and release
  // the tail on every single arrival.
  const selfScrolling = useRef(false);

  const total = count * rowHeight;
  const first = Math.max(0, Math.floor(scrollTop / rowHeight) - overscan);
  const visible = Math.ceil(height / rowHeight) + overscan * 2;
  const last = Math.min(count, first + visible);

  const onScroll = useCallback(
    (event: React.UIEvent<HTMLDivElement>) => {
      const element = event.currentTarget;
      setScrollTop(element.scrollTop);
      if (selfScrolling.current) return;
      if (!onFollowChange) return;
      const distance =
        element.scrollHeight - element.scrollTop - element.clientHeight;
      const atBottom = distance <= rowHeight;
      if (atBottom !== follow) onFollowChange(atBottom);
    },
    [follow, onFollowChange, rowHeight],
  );

  // Runs again for every new row, not only when follow is switched on: a
  // tail that does not move when lines arrive is not following.
  useLayoutEffect(() => {
    if (!follow || count === 0) return;
    const element = viewport.current;
    if (!element) return;
    selfScrolling.current = true;
    element.scrollTop = element.scrollHeight;
    setScrollTop(element.scrollTop);
    // Released on the next frame: the scroll event this write causes is
    // dispatched asynchronously, and it must not be read as the user leaving
    // the tail.
    const id = window.setTimeout(() => {
      selfScrolling.current = false;
    }, 0);
    return () => window.clearTimeout(id);
  }, [follow, count]);

  // A full list drops rows off its front as new ones arrive. Held, the same
  // pixel offset would then show later rows, so the offset moves with them.
  const seenDropped = useRef(headDropped);
  useLayoutEffect(() => {
    const moved = headDropped - seenDropped.current;
    seenDropped.current = headDropped;
    if (moved <= 0 || follow) return;
    const element = viewport.current;
    if (!element) return;
    selfScrolling.current = true;
    element.scrollTop = Math.max(0, element.scrollTop - moved * rowHeight);
    setScrollTop(element.scrollTop);
    const id = window.setTimeout(() => {
      selfScrolling.current = false;
    }, 0);
    return () => window.clearTimeout(id);
  }, [headDropped, follow, rowHeight]);

  useLayoutEffect(() => {
    if (!scrollTo) return;
    const element = viewport.current;
    if (!element) return;
    selfScrolling.current = true;
    // A third of the way down, not at the very top: a log line means nothing
    // without the lines that came before it.
    const target = Math.max(0, scrollTo.index * rowHeight - height / 3);
    element.scrollTop = target;
    setScrollTop(target);
    const id = window.setTimeout(() => {
      selfScrolling.current = false;
    }, 0);
    return () => window.clearTimeout(id);
  }, [scrollTo, rowHeight, height]);

  const rows: React.ReactNode[] = [];
  for (let index = first; index < last; index += 1) rows.push(renderRow(index));

  return (
    // A `section` with an accessible name is a region, which supports the
    // label; a bare `div` does not, and a scroll container the keyboard can
    // reach has to announce what it holds.
    <section
      ref={viewport}
      onScroll={onScroll}
      role={role}
      aria-label={ariaLabel}
      className={className}
      style={{ height, overflowY: "auto", overflowX: "hidden" }}
    >
      <div style={{ height: total, position: "relative" }}>
        <div
          style={{
            position: "absolute",
            top: first * rowHeight,
            left: 0,
            right: 0,
          }}
        >
          {rows}
        </div>
      </div>
    </section>
  );
}

/**
 * How tall a windowed list may be inside a column that scrolls on its own.
 *
 * A nested scroller has to be short enough that the outer column is obviously
 * still the thing being scrolled, and tall enough to be worth having.
 */
export function useViewportHeight(
  rowHeight: number,
  rows: number,
  max: number,
) {
  const [height, setHeight] = useState(() =>
    Math.min(max, Math.max(rowHeight * 3, rows * rowHeight)),
  );
  useEffect(() => {
    setHeight(Math.min(max, Math.max(rowHeight * 3, rows * rowHeight)));
  }, [rowHeight, rows, max]);
  return height;
}
