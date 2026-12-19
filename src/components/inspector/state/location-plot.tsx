"use client";

/**
 * The position plot: the route's path, the live track and the device, drawn
 * on an equirectangular frame. A click, or the arrow keys and Enter, send the
 * device to a point.
 *
 * The plot draws the route's own geometry rather than map tiles it has no way
 * to fetch. The faint dashed line is where the file says the route goes; the
 * solid line is where the device was sent.
 */

import type { TFunction } from "i18next";
import {
  type CSSProperties,
  type KeyboardEvent,
  type MouseEvent,
  useEffect,
  useRef,
  useState,
} from "react";

import { Figure } from "@/components/inspector/kit";
import {
  formatLongitude,
  formatPosition,
} from "@/components/inspector/state/location-format";
import {
  BOTTOM,
  centre,
  extentFor,
  type LatLon,
  LEFT,
  nudge,
  PLOT_H,
  PLOT_W,
  pathFor,
  project,
  RIGHT,
  TOP,
  turnTo,
  unproject,
} from "@/components/inspector/state/location-geometry";
import type { RouteTrace } from "@/hooks/route-trace";
import { cn } from "@/lib/utils";
import type { RoutePreview, RouteStatus } from "@/types/geo";

/** What the device marker shows. */
export interface Marker {
  at: LatLon;
  /** A route fix carries a heading; a pin set by hand does not. */
  bearing: number | null;
  /** Changes with each pin set by hand, so its ring plays once. */
  pingKey: string | null;
  /** CSS custom properties for `.geo-marker`. See `markerMotion`. */
  motion: Record<string, string>;
}

/** Most segments of the preview line. The backend sends at most about 500. */
const PREVIEW_SEGMENTS = 500;

export function Plot({
  route,
  preview,
  trace,
  marker,
  onPick,
  t,
}: {
  route: RouteStatus | null;
  preview: RoutePreview | null;
  trace: RouteTrace;
  marker: Marker | null;
  /** Send the device to a point. Null while that is not possible. */
  onPick: ((at: LatLon) => void) | null;
  t: TFunction;
}) {
  const [target, setTarget] = useState<LatLon | null>(null);
  const extent = extentFor(route?.route.bounds, [marker?.at]);

  // While the route plays, the marker glides along the newest segment, so the
  // line stops one fix behind it and never runs ahead of the marker.
  const playing = route?.state === "playing";
  const drawn = playing ? trace.points.slice(0, -1) : trace.points;
  const track = pathFor(drawn, extent);
  const planned = preview
    ? pathFor(preview.points, extent, PREVIEW_SEGMENTS)
    : "";

  const here = marker ? project(marker.at, extent) : null;
  const start = route?.route.first ? project(route.route.first, extent) : null;
  const finish = route?.route.last ? project(route.route.last, extent) : null;
  const aim = onPick && target ? project(target, extent) : null;

  // The heading turns the short way from the one before it.
  const heading = useRef(0);
  const rotation =
    marker?.bearing === null || marker?.bearing === undefined
      ? null
      : turnTo(heading.current, marker.bearing);
  useEffect(() => {
    if (rotation !== null) heading.current = rotation;
  }, [rotation]);

  const pick = (event: MouseEvent<SVGSVGElement>) => {
    if (!onPick) return;
    const box = event.currentTarget.getBoundingClientRect();
    if (box.width === 0 || box.height === 0) return;
    const x = ((event.clientX - box.left) / box.width) * PLOT_W;
    const y = ((event.clientY - box.top) / box.height) * PLOT_H;
    setTarget(null);
    onPick(unproject(x, y, extent));
  };

  const keys = (event: KeyboardEvent<SVGSVGElement>) => {
    if (!onPick) return;
    if (event.key === "Escape" && target) {
      event.preventDefault();
      setTarget(null);
      return;
    }
    if ((event.key === "Enter" || event.key === " ") && target) {
      event.preventDefault();
      onPick(target);
      setTarget(null);
      return;
    }
    const next = nudge(
      target ?? marker?.at ?? centre(extent),
      event.key,
      extent,
      event.shiftKey,
    );
    if (next) {
      event.preventDefault();
      setTarget(next);
    }
  };

  const detail = route
    ? t("deviceState.location.plotRoute")
    : t("deviceState.location.plotWorld");

  return (
    <Figure
      caption={
        aim && target ? (
          <span aria-live="polite" className="font-data">
            {t("deviceState.location.target", {
              position: formatPosition(target, t),
            })}
          </span>
        ) : (
          <span className="font-data flex w-full justify-between gap-3">
            <span>{formatLongitude(extent.west, t)}</span>
            <span>{formatLongitude(extent.east, t)}</span>
          </span>
        )
      }
      className="[&>figcaption]:w-full"
    >
      <svg
        viewBox={`0 0 ${PLOT_W} ${PLOT_H}`}
        className={cn(
          "block h-auto w-full rounded-[18px]",
          onPick && "cursor-crosshair",
        )}
        role={onPick ? "application" : "img"}
        aria-label={
          onPick
            ? t("deviceState.location.plotPickLabel", { detail })
            : t("deviceState.location.plotLabel", { detail })
        }
        tabIndex={onPick ? 0 : undefined}
        onClick={onPick ? pick : undefined}
        onKeyDown={onPick ? keys : undefined}
        onBlur={() => setTarget(null)}
      >
        <rect
          x={0.75}
          y={0.75}
          width={PLOT_W - 1.5}
          height={PLOT_H - 1.5}
          rx={18}
          fill="var(--sec-well)"
        />

        {/* Quarter lines. On the world extent the middle pair are the
            equator and the prime meridian. */}
        {[0.25, 0.5, 0.75].map((at) => (
          <g key={at}>
            <line
              x1={LEFT + (RIGHT - LEFT) * at}
              x2={LEFT + (RIGHT - LEFT) * at}
              y1={TOP}
              y2={BOTTOM}
              stroke="var(--hairline)"
              strokeWidth={1}
              strokeDasharray={at === 0.5 ? undefined : "2 4"}
            />
            <line
              x1={LEFT}
              x2={RIGHT}
              y1={TOP + (BOTTOM - TOP) * at}
              y2={TOP + (BOTTOM - TOP) * at}
              stroke="var(--hairline)"
              strokeWidth={1}
              strokeDasharray={at === 0.5 ? undefined : "2 4"}
            />
          </g>
        ))}

        {/* Where the file says the route goes: dashed, because it is planned. */}
        {planned ? (
          <path
            d={planned}
            fill="none"
            stroke="var(--faint)"
            strokeWidth={1.5}
            strokeDasharray="3 4"
            strokeLinejoin="round"
            strokeLinecap="round"
          />
        ) : null}

        {/* Where the device was sent. */}
        {track ? (
          <path
            d={track}
            fill="none"
            stroke="var(--ink)"
            strokeWidth={2}
            strokeLinejoin="round"
            strokeLinecap="round"
          />
        ) : null}

        {/* Where the route begins and ends. */}
        {start ? (
          <circle
            key={`start-${start.join()}`}
            cx={start[0]}
            cy={start[1]}
            r={3.5}
            fill="var(--muted)"
            className="sec-arrive"
          />
        ) : null}
        {finish ? (
          <circle
            key={`finish-${finish.join()}`}
            cx={finish[0]}
            cy={finish[1]}
            r={6.5}
            fill="none"
            stroke="var(--muted)"
            strokeWidth={1.5}
            className="sec-arrive"
            style={{ "--i": 2 } as CSSProperties}
          />
        ) : null}

        {/* The keyboard target: Enter sends the device here. */}
        {aim ? (
          <path
            d={`M ${aim[0] - 7} ${aim[1]} H ${aim[0] + 7} M ${aim[0]} ${aim[1] - 7} V ${aim[1] + 7}`}
            stroke="var(--ink)"
            strokeWidth={1.5}
            strokeLinecap="round"
          />
        ) : null}

        {/* The device. Drawn about its own origin, so the translate puts its
            centre exactly on the coordinate. */}
        {marker && here ? (
          <g
            className="geo-marker"
            style={
              {
                transform: `translate(${here[0].toFixed(2)}px, ${here[1].toFixed(2)}px)`,
                ...marker.motion,
              } as CSSProperties
            }
          >
            {marker.pingKey ? (
              <circle
                key={marker.pingKey}
                r={6}
                fill="none"
                stroke="var(--ink)"
                strokeWidth={1.5}
                className="geo-ping"
              />
            ) : null}
            {rotation !== null ? (
              <g
                className="geo-heading"
                style={{ transform: `rotate(${rotation.toFixed(1)}deg)` }}
              >
                <path
                  d="M 0 -8 L 6 6 L 0 2.5 L -6 6 Z"
                  fill="var(--ink)"
                  stroke="var(--panel)"
                  strokeWidth={1.5}
                  strokeLinejoin="round"
                />
              </g>
            ) : (
              <circle
                r={5}
                fill="var(--ink)"
                stroke="var(--panel)"
                strokeWidth={2}
              />
            )}
          </g>
        ) : null}
      </svg>
    </Figure>
  );
}
