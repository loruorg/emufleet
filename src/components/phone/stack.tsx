"use client";

import {
  type ReactNode,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";
import { LayerContext } from "@/components/phone/layer";
import { Screen } from "@/components/phone/screen";
import {
  panes,
  type Route,
  screens,
  type TabId,
  useShell,
} from "@/components/shell/shell-context";
import { SurfaceBoundary } from "@/components/shell/surface-boundary";

/** A drag that starts this close to the left edge is a back swipe. */
const EDGE_PX = 28;
/** Off screen to the right: where a push starts and a pop ends. */
const OFF_RIGHT = "translate3d(100%, 0, 0)";
/** The `push` and `pop` durations of DESIGN.md, in ms. */
const PUSH_MS = 380;
const POP_MS = 300;
/** A tab switch: quick, because it happens many times a day. */
const TAB_MS = 240;
const PUSH_EASE = "cubic-bezier(0.32, 0.72, 0, 1)";
const SETTLE_EASE = "cubic-bezier(0.16, 1, 0.3, 1)";

/** The app or the system asks for reduced motion. */
function motionReduced(): boolean {
  if (typeof window === "undefined") return true;
  return (
    document.documentElement.dataset.motion === "reduced" ||
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  );
}

/**
 * True when a sideways wheel over `target` scrolls an element between it and
 * `root`, so the wheel belongs to that element and not to the back swipe.
 */
function horizontalScroller(target: Element | null, root: Element): boolean {
  for (let node = target; node && node !== root; node = node.parentElement) {
    if (node.scrollWidth <= node.clientWidth + 1) continue;
    const overflow = getComputedStyle(node).overflowX;
    if (overflow === "auto" || overflow === "scroll") return true;
  }
  return false;
}

interface Leaving {
  route: Route;
  depth: number;
}

/**
 * One tab: its root pane with the tab's pushed screens stacked over it.
 *
 * Every screen keeps one React instance from push to pop. A popped screen
 * stays in the same keyed list while it slides out, so its scroll, drafts and
 * finished entrances do not reset during the exit. Push and pop are WAAPI
 * animations on a layer at rest; a pop starts from the transform the layer
 * has at that moment, so Back during a push or a drag does not jump.
 */
export function TabStack({ tab, active }: { tab: TabId; active: boolean }) {
  const { t } = useTranslation();
  const { stacks, nav, pop } = useShell();
  const stack = stacks[tab];
  const entries = panes.useEntries();
  const root = entries.find((entry) => entry.id === tab);
  const box = useRef<HTMLDivElement>(null);
  const elements = useRef(new Map<string, HTMLDivElement>());
  // The element that had focus when a route was pushed, to restore on pop.
  const returnFocus = useRef(new Map<string, HTMLElement>());

  // Derived during render, so the popped screen is never out of the list for
  // one commit (that would unmount it).
  const [seen, setSeen] = useState(stack);
  const [leaving, setLeaving] = useState<Leaving[]>([]);
  const [entered, setEntered] = useState<string | null>(null);
  const [focusTo, setFocusTo] = useState<{
    key: string;
    target: HTMLElement | null;
  } | null>(null);
  if (seen !== stack) {
    const kept = new Set(stack.map((route) => route.key));
    const wasTop = seen.at(-1);
    const top = stack.at(-1);
    setSeen(stack);
    if (wasTop && !kept.has(wasTop.key)) {
      // Only the screen that was on top is seen leaving.
      if (active && !motionReduced()) {
        setLeaving((prev) =>
          prev.some((item) => item.route.key === wasTop.key)
            ? prev
            : [...prev, { route: wasTop, depth: seen.length }],
        );
      }
      if (entered && !kept.has(entered)) setEntered(null);
      if (active) {
        setFocusTo({
          key: top?.key ?? "root",
          target: returnFocus.current.get(wasTop.key) ?? null,
        });
      }
      for (const route of seen) {
        if (!kept.has(route.key)) returnFocus.current.delete(route.key);
      }
    }
    if (top && top.key !== wasTop?.key && kept.has(top.key)) {
      const pushed = !seen.some((route) => route.key === top.key);
      if (pushed && nav.kind === "push") {
        if (active && typeof document !== "undefined") {
          const focused = document.activeElement;
          if (focused instanceof HTMLElement) {
            returnFocus.current.set(top.key, focused);
          }
        }
        setEntered(motionReduced() ? null : top.key);
        if (active) setFocusTo({ key: top.key, target: null });
      }
    }
  }

  // The pushed screen slides in from the right.
  useLayoutEffect(() => {
    if (!entered) return;
    const element = elements.current.get(entered);
    if (!element) return;
    const animation = element.animate(
      [{ transform: OFF_RIGHT }, { transform: "none" }],
      { duration: PUSH_MS, easing: PUSH_EASE },
    );
    let live = true;
    animation.finished.then(
      () => {
        if (live) setEntered((key) => (key === entered ? null : key));
      },
      () => {},
    );
    return () => {
      live = false;
    };
  }, [entered]);

  // A popped screen slides out from where it is now.
  useLayoutEffect(() => {
    for (const { route } of leaving) {
      const element = elements.current.get(route.key);
      if (!element || element.dataset.leaving === "running") continue;
      element.dataset.leaving = "running";
      const from = getComputedStyle(element).transform;
      for (const running of element.getAnimations()) running.cancel();
      element.style.transform = "";
      const animation = element.animate(
        [
          { transform: from === "none" ? "none" : from },
          { transform: OFF_RIGHT },
        ],
        {
          duration: POP_MS,
          easing: PUSH_EASE,
          fill: "forwards",
        },
      );
      const done = () =>
        setLeaving((prev) =>
          prev.filter((item) => item.route.key !== route.key),
        );
      animation.finished.then(done, done);
    }
  }, [leaving]);

  // Push moves focus to the new title; pop puts it back on the row that
  // pushed, or on the title when that row is gone.
  useEffect(() => {
    if (!focusTo) return;
    setFocusTo(null);
    const target = focusTo.target;
    if (target?.isConnected && !target.closest("[inert]")) {
      target.focus({ preventScroll: true });
      return;
    }
    elements.current
      .get(focusTo.key)
      ?.querySelector<HTMLElement>("[data-screen-title]")
      ?.focus({ preventScroll: true });
  }, [focusTo]);

  // The tab root slides in from the side its tab sits on, a short way, so
  // the bar reads as a row of places. Never on mount, never for a shortcut.
  const serial = nav.serial;
  const kind = nav.kind;
  const dir = nav.dir ?? 1;
  const instant = nav.instant === true;
  useEffect(() => {
    if (!active || kind !== "tab" || serial === 0 || instant) return;
    if (motionReduced()) return;
    box.current?.animate(
      [
        { opacity: 0.55, transform: `translate3d(${dir * 1.25}rem, 0, 0)` },
        { opacity: 1, transform: "none" },
      ],
      { duration: TAB_MS, easing: SETTLE_EASE },
    );
  }, [active, kind, serial, dir, instant]);

  useSwipeBack(box, active && stack.length > 0, pop);

  const layers: {
    key: string;
    node: ReactNode;
    depth: number;
    leaving: boolean;
  }[] = [
    {
      key: "root",
      depth: 0,
      leaving: false,
      node: root ? (
        root.screen ? (
          root.render()
        ) : (
          <Screen title={root.label}>{root.render()}</Screen>
        )
      ) : (
        <p className="text-muted p-6 text-sm">{t("shell.canvas.empty")}</p>
      ),
    },
    ...stack.map((route, index) => ({
      key: route.key,
      depth: index + 1,
      leaving: false,
      node: <RoutedScreen route={route} />,
    })),
    ...leaving
      .filter((item) => !stack.some((route) => route.key === item.route.key))
      .map((item) => ({
        key: item.route.key,
        depth: item.depth,
        leaving: true,
        node: <RoutedScreen route={item.route} />,
      })),
  ];
  const topKey = stack.at(-1)?.key ?? "root";

  return (
    <div ref={box} className="tab-root" data-active={active} inert={!active}>
      {layers.map((layer) => {
        const isTop = layer.key === topKey;
        return (
          <div
            key={layer.key}
            ref={(element) => {
              if (element) elements.current.set(layer.key, element);
              else elements.current.delete(layer.key);
            }}
            className="stack-layer"
            data-under={isTop || layer.leaving ? undefined : ""}
            data-enter={isTop && layer.key === entered ? "push" : undefined}
            data-leave={layer.leaving ? "" : undefined}
            aria-hidden={layer.leaving ? true : undefined}
            inert={!isTop}
          >
            <LayerContext.Provider value={{ depth: layer.depth }}>
              <SurfaceBoundary label={root?.label ?? tab}>
                {layer.node}
              </SurfaceBoundary>
            </LayerContext.Provider>
          </div>
        );
      })}
    </div>
  );
}

function RoutedScreen({ route }: { route: Route }) {
  const { t } = useTranslation();
  const entries = screens.useEntries();
  const entry = entries.find((candidate) => candidate.id === route.screen);
  if (!entry) {
    return (
      <Screen title={t("phone.missingTitle")} compact>
        <p className="text-muted px-5 py-6 text-sm">
          {t("phone.missingScreen")}
        </p>
      </Screen>
    );
  }
  return <>{entry.render(route.params)}</>;
}

/* -------------------------------------------------------------------------
 * Back gestures
 * ---------------------------------------------------------------------- */

/**
 * Drag from the left edge, or swipe two fingers right on a trackpad, to go
 * back. The drag moves the top screen with the pointer and uncovers the one
 * under it; letting go past a third of the width, or with a flick, pops.
 *
 * A two-finger swipe over something that scrolls sideways (a code block, a
 * strip of thumbnails) or that takes gestures itself (`data-swipe-ignore`:
 * the device picture, the 3D stage) scrolls that thing and does not go back.
 */
function useSwipeBack(
  box: React.RefObject<HTMLDivElement | null>,
  enabled: boolean,
  onPop: () => void,
) {
  const onPopRef = useRef(onPop);
  onPopRef.current = onPop;

  useEffect(() => {
    const element = box.current;
    if (!element || !enabled) return;

    let drag: {
      id: number;
      startX: number;
      lastX: number;
      lastT: number;
      velocity: number;
      top: HTMLElement;
      under: HTMLElement | null;
      width: number;
    } | null = null;

    const layers = () =>
      [
        ...element.querySelectorAll<HTMLElement>(":scope > .stack-layer"),
      ].filter((layer) => !layer.hasAttribute("data-leave"));

    const release = (layer: HTMLElement | null, keepTransform: boolean) => {
      if (!layer) return;
      if (!keepTransform) layer.style.transform = "";
      layer.style.removeProperty("--cover");
      layer.removeAttribute("data-dragging");
    };

    const onDown = (event: PointerEvent) => {
      if (event.button !== 0 || (event.pointerType === "mouse" && event.altKey))
        return;
      const rect = element.getBoundingClientRect();
      if (event.clientX - rect.left > EDGE_PX) return;
      const list = layers();
      const top = list.at(-1);
      if (!top) return;
      drag = {
        id: event.pointerId,
        startX: event.clientX,
        lastX: event.clientX,
        lastT: event.timeStamp,
        velocity: 0,
        top,
        under: list.at(-2) ?? null,
        width: rect.width,
      };
    };

    const onMove = (event: PointerEvent) => {
      if (!drag || event.pointerId !== drag.id) return;
      const dx = Math.max(0, event.clientX - drag.startX);
      if (!drag.top.hasAttribute("data-dragging")) {
        if (dx < 6) return;
        element.setPointerCapture(event.pointerId);
        drag.top.setAttribute("data-dragging", "");
        drag.under?.setAttribute("data-dragging", "");
      }
      const dt = Math.max(1, event.timeStamp - drag.lastT);
      drag.velocity = (event.clientX - drag.lastX) / dt;
      drag.lastX = event.clientX;
      drag.lastT = event.timeStamp;
      const progress = Math.min(1, dx / drag.width);
      drag.top.style.transform = `translate3d(${dx}px,0,0)`;
      if (drag.under) {
        drag.under.style.transform = `translate3d(${-28 * (1 - progress)}%,0,0)`;
        drag.under.style.setProperty("--cover", String(1 - progress));
      }
      event.preventDefault();
    };

    const onUp = (event: PointerEvent) => {
      if (!drag || event.pointerId !== drag.id) return;
      const current = drag;
      drag = null;
      if (!current.top.hasAttribute("data-dragging")) return;
      const dx = Math.max(0, event.clientX - current.startX);
      const commit = dx > current.width / 3 || current.velocity > 0.6;
      release(current.under, false);
      // A committed drag keeps its offset: the pop starts from it.
      release(current.top, commit);
      if (commit) onPopRef.current();
    };

    let wheelSum = 0;
    let wheelTimer = 0;
    const onWheel = (event: WheelEvent) => {
      if (Math.abs(event.deltaX) <= Math.abs(event.deltaY)) return;
      const target = event.target instanceof Element ? event.target : null;
      if (target?.closest("[data-swipe-ignore]")) return;
      if (horizontalScroller(target, element)) return;
      wheelSum += event.deltaX;
      window.clearTimeout(wheelTimer);
      wheelTimer = window.setTimeout(() => {
        wheelSum = 0;
      }, 220);
      if (wheelSum < -140) {
        wheelSum = 0;
        onPopRef.current();
      }
    };

    element.addEventListener("pointerdown", onDown);
    element.addEventListener("pointermove", onMove);
    element.addEventListener("pointerup", onUp);
    element.addEventListener("pointercancel", onUp);
    element.addEventListener("wheel", onWheel, { passive: true });
    return () => {
      element.removeEventListener("pointerdown", onDown);
      element.removeEventListener("pointermove", onMove);
      element.removeEventListener("pointerup", onUp);
      element.removeEventListener("pointercancel", onUp);
      element.removeEventListener("wheel", onWheel);
      window.clearTimeout(wheelTimer);
    };
  }, [box, enabled]);
}
