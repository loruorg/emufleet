"use client";

import {
  type KeyboardEvent,
  type PointerEvent,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";

import { Minimize, Plus } from "@/components/icons";
import { Crosshair } from "@/components/icons/phones";
import { useCities } from "@/components/phones/map/cities";
import { drawMap, readTones } from "@/components/phones/map/draw";
import {
  fit,
  type LatLon,
  MAX_ZOOM,
  pan,
  type Size,
  scaleBar,
  settle,
  toEarth,
  toScreen,
  type View,
  wrap,
  zoomAt,
} from "@/components/phones/map/view";
import { useWorld } from "@/components/phones/map/world";
import { useMotionReduced } from "@/hooks/use-motion-preference";

/** A finger that moves this far drags the map, it does not press it. */
const SLOP_PX = 5;
const FLY_MS = 620;
/** What an arrow key moves the pin by. */
const KEY_PX = 24;

interface PlaceMapProps {
  place: LatLon;
  /** What a screen reader says for the pin: the name of the place. */
  name: string;
  /** Degrees of the way it goes, or null while it stands. */
  bearing: number | null;
  track: readonly LatLon[];
  isPlanned: boolean;
  /** Changes when the map has to go to the place, as after a search. */
  jump: number;
  /** Changes when the map has to show the whole track. */
  overview: number;
  onPick: (at: LatLon) => void;
}

/** The map: a press puts the pin there, a drag and a wheel move the map. */
export function PlaceMap({
  place,
  name,
  bearing,
  track,
  isPlanned,
  jump,
  overview,
  onPick,
}: PlaceMapProps) {
  const { t } = useTranslation();
  const world = useWorld();
  const cities = useCities();
  const reduced = useMotionReduced();
  const box = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const [size, setSize] = useState<Size>({ width: 0, height: 0 });
  const [view, setView] = useState<View>({ ...place, zoom: 8.5 });
  const [theme, setTheme] = useState(0);
  const latest = useRef({ view, size, place, track });
  latest.current = { view, size, place, track };

  useLayoutEffect(() => {
    const element = box.current;
    if (!element) return;
    const measure = () => {
      const next = {
        width: element.clientWidth,
        height: element.clientHeight,
      };
      setSize(next);
      setView((old) => settle(old, next));
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  // The canvas has no CSS: another theme draws it again.
  useEffect(() => {
    const observer = new MutationObserver(() => setTheme((value) => value + 1));
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["class"],
    });
    return () => observer.disconnect();
  }, []);

  // biome-ignore lint/correctness/useExhaustiveDependencies: `theme` stands for the tones that the canvas reads.
  useLayoutEffect(() => {
    const element = canvas.current;
    if (!element || size.width === 0) return;
    const ratio = Math.min(window.devicePixelRatio || 1, 3);
    const [width, height] = [
      Math.round(size.width * ratio),
      Math.round(size.height * ratio),
    ];
    if (element.width !== width) element.width = width;
    if (element.height !== height) element.height = height;
    drawMap(
      element,
      { view, size, world, cities, pin: place, track, isPlanned },
      readTones(element),
    );
  }, [view, size, world, cities, place, track, isPlanned, theme]);

  const flight = useRef(0);
  const flyTo = useCallback(
    (target: View) => {
      cancelAnimationFrame(flight.current);
      const { view: from, size: room } = latest.current;
      const to = settle(target, room);
      if (reduced || document.visibilityState !== "visible") {
        setView(to);
        return;
      }
      const start = performance.now();
      // A far flight goes up first, so that the eye can follow it.
      const way = toScreen(to, from, room);
      const far = Math.hypot(way.x - room.width / 2, way.y - room.height / 2);
      const lift = Math.min(
        5,
        Math.max(0, Math.log2(far / Math.max(room.width, 1))),
      );
      const turn = wrap(to.longitude - from.longitude);
      const step = (now: number) => {
        const part = Math.min(1, (now - start) / FLY_MS);
        const eased = 1 - (1 - part) ** 3;
        setView(
          part === 1
            ? to
            : settle(
                {
                  latitude:
                    from.latitude + (to.latitude - from.latitude) * eased,
                  longitude: from.longitude + turn * eased,
                  zoom:
                    from.zoom +
                    (to.zoom - from.zoom) * eased -
                    lift * Math.sin(Math.PI * eased),
                },
                room,
              ),
        );
        if (part < 1) flight.current = requestAnimationFrame(step);
      };
      flight.current = requestAnimationFrame(step);
    },
    [reduced],
  );
  useEffect(() => () => cancelAnimationFrame(flight.current), []);

  const showPlace = useCallback(
    () =>
      flyTo({
        ...latest.current.place,
        zoom: Math.max(latest.current.view.zoom, 9),
      }),
    [flyTo],
  );
  const firstJump = useRef(jump);
  useEffect(() => {
    if (jump !== firstJump.current) showPlace();
    firstJump.current = jump;
  }, [jump, showPlace]);
  const firstOverview = useRef(overview);
  useEffect(() => {
    if (overview !== firstOverview.current) {
      const whole = fit(latest.current.track, latest.current.size);
      if (whole) flyTo(whole);
    }
    firstOverview.current = overview;
  }, [overview, flyTo]);

  // React listens to wheels passively, and this one must not scroll the page.
  useEffect(() => {
    const element = box.current;
    if (!element) return;
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      event.stopPropagation();
      cancelAnimationFrame(flight.current);
      const corner = element.getBoundingClientRect();
      const at = {
        x: event.clientX - corner.left,
        y: event.clientY - corner.top,
      };
      const lines = event.deltaMode === WheelEvent.DOM_DELTA_LINE ? 18 : 1;
      // A pinch on a touch pad is a wheel with the control key.
      const pace = event.ctrlKey ? 0.012 : 0.0035;
      const steps = Math.max(-1, Math.min(1, -event.deltaY * lines * pace));
      setView((old) => zoomAt(old, steps, at, latest.current.size));
    };
    element.addEventListener("wheel", onWheel, { passive: false });
    return () => element.removeEventListener("wheel", onWheel);
  }, []);

  const fingers = useRef(new Map<number, { x: number; y: number }>());
  const moved = useRef(0);

  const point = (event: PointerEvent) => {
    const corner = event.currentTarget.getBoundingClientRect();
    return { x: event.clientX - corner.left, y: event.clientY - corner.top };
  };
  const onPointerDown = (event: PointerEvent) => {
    // A drag that starts at the edge moves the map, not the screen.
    event.stopPropagation();
    if (event.button !== 0) return;
    cancelAnimationFrame(flight.current);
    event.currentTarget.setPointerCapture(event.pointerId);
    if (fingers.current.size === 0) moved.current = 0;
    fingers.current.set(event.pointerId, point(event));
  };
  const onPointerMove = (event: PointerEvent) => {
    const before = fingers.current.get(event.pointerId);
    if (!before) return;
    const now = point(event);
    const others = [...fingers.current]
      .filter(([id]) => id !== event.pointerId)
      .map(([, at]) => at);
    moved.current += Math.hypot(now.x - before.x, now.y - before.y);
    if (moved.current < SLOP_PX) return;
    fingers.current.set(event.pointerId, now);
    const [other] = others;
    if (!other) {
      setView((old) => pan(old, now.x - before.x, now.y - before.y, size));
      return;
    }
    const apart = (at: { x: number; y: number }) =>
      Math.max(1, Math.hypot(at.x - other.x, at.y - other.y));
    const middle = { x: (now.x + other.x) / 2, y: (now.y + other.y) / 2 };
    setView((old) =>
      zoomAt(
        pan(old, (now.x - before.x) / 2, (now.y - before.y) / 2, size),
        Math.log2(apart(now) / apart(before)),
        middle,
        size,
      ),
    );
  };
  const onPointerUp = (event: PointerEvent) => {
    const known = fingers.current.delete(event.pointerId);
    if (!known || fingers.current.size > 0 || moved.current >= SLOP_PX) return;
    onPick(toEarth(point(event), view, size));
  };
  const onPointerCancel = (event: PointerEvent) => {
    fingers.current.delete(event.pointerId);
    moved.current = SLOP_PX;
  };

  const closer = (steps: number) => {
    const { view: now } = latest.current;
    flyTo({ ...now, zoom: now.zoom + steps });
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    const step: Record<string, [number, number]> = {
      ArrowLeft: [-KEY_PX, 0],
      ArrowRight: [KEY_PX, 0],
      ArrowUp: [0, -KEY_PX],
      ArrowDown: [0, KEY_PX],
    };
    const by = step[event.key];
    if (by) {
      event.preventDefault();
      const at = toScreen(place, view, size);
      const next = toEarth({ x: at.x + by[0], y: at.y + by[1] }, view, size);
      onPick(next);
      const seen = toScreen(next, view, size);
      const edge = 40;
      if (
        seen.x < edge ||
        seen.y < edge ||
        seen.x > size.width - edge ||
        seen.y > size.height - edge
      )
        setView(settle({ ...next, zoom: view.zoom }, size));
      return;
    }
    if (event.key === "+" || event.key === "=") closer(1);
    else if (event.key === "-") closer(-1);
    else return;
    event.preventDefault();
  };

  const pin = toScreen(place, view, size);
  const scale = scaleBar(view);

  return (
    <div className="place-map relative overflow-hidden">
      <div
        ref={box}
        role="application"
        // biome-ignore lint/a11y/noNoninteractiveTabindex: the arrow keys move the pin.
        tabIndex={0}
        aria-label={t("phones.place.map", { name })}
        onKeyDown={onKeyDown}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerCancel}
        className="absolute inset-0 cursor-crosshair touch-none outline-offset-[-3px]"
      >
        <canvas ref={canvas} className="map-tones absolute inset-0 size-full" />
        <span
          aria-hidden="true"
          className="pointer-events-none absolute top-0 left-0"
          style={{
            transform: `translate3d(${pin.x}px, ${pin.y}px, 0)`,
            visibility: size.width === 0 ? "hidden" : undefined,
          }}
        >
          {bearing === null ? <StandingPin key={jump} /> : null}
          {bearing === null ? null : <MovingPin bearing={bearing} />}
        </span>
      </div>

      <div className="absolute right-2 bottom-2 flex flex-col gap-1">
        <MapButton
          label={t("phones.place.closer")}
          disabled={view.zoom >= MAX_ZOOM}
          onPress={() => closer(1)}
        >
          <Plus className="size-5" />
        </MapButton>
        <MapButton label={t("phones.place.further")} onPress={() => closer(-1)}>
          <span className="-translate-y-[4.5px]">
            <Minimize className="size-5" />
          </span>
        </MapButton>
        <MapButton label={t("phones.place.toPin")} onPress={showPlace}>
          <Crosshair className="size-5" />
        </MapButton>
      </div>

      <span
        aria-hidden="true"
        className="map-scale font-data text-micro text-ink pointer-events-none absolute bottom-2.5 left-3"
        style={{ width: scale.width }}
      >
        {scale.kilometers < 1
          ? `${scale.kilometers * 1000} m`
          : `${scale.kilometers} km`}
      </span>
    </div>
  );
}

function MapButton({
  label,
  disabled,
  onPress,
  children,
}: {
  label: string;
  disabled?: boolean;
  onPress: () => void;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      disabled={disabled}
      onClick={onPress}
      className="pill bg-float text-ink hover:bg-raised-hover grid size-9 place-items-center rounded-full"
    >
      {children}
    </button>
  );
}

/** The point of the drop is the place. */
function StandingPin() {
  return (
    <svg
      viewBox="0 0 28 36"
      aria-hidden="true"
      className="map-pin absolute h-9 w-7"
      style={{ left: -14, top: -34 }}
    >
      <path
        d="M14 34.5c-1 0-11.5-11.2-11.5-20.3a11.5 11.5 0 0 1 23 0c0 9.1-10.5 20.3-11.5 20.3Z"
        fill="var(--ink)"
        stroke="var(--ground)"
        strokeWidth="2"
      />
      <circle cx="14" cy="14" r="4.2" fill="var(--ground)" />
    </svg>
  );
}

/** On the way: an arrow in the direction that it goes. */
function MovingPin({ bearing }: { bearing: number }) {
  return (
    <svg
      viewBox="0 0 36 36"
      aria-hidden="true"
      className="absolute size-9"
      style={{ left: -18, top: -18, transform: `rotate(${bearing}deg)` }}
    >
      <path
        d="M18 4.5 28.5 29.5 18 24.2 7.5 29.5Z"
        fill="var(--ink)"
        stroke="var(--ground)"
        strokeWidth="2.5"
        strokeLinejoin="round"
      />
    </svg>
  );
}
