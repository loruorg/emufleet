"use client";

import { useId } from "react";

import { firstLetter } from "@/components/compat/grid-model";
import { cn } from "@/lib/utils";
import type { CompatApp } from "@/types/compat";
import type { PhoneFront as Front, PhoneModel } from "@/types/phones";

/** For a phone whose model this catalog does not know. */
const PLAIN: Front = {
  width: 71,
  height: 150,
  corner: 9,
  screen: { x: 2.5, y: 2.5, width: 66, height: 145, corner: 7 },
  camera: { shape: "hole", x: 35.5, y: 7, width: 3.6, height: 3.6 },
};

/** Icons on one line of the glass, as on most home screens. */
const COLUMNS = 4;
/** Below this the icons are dots, and the glass stays dark. */
const SMALLEST_ICON = 7;

/**
 * The front of a model, drawn from its measures. The glass shows the apps that
 * the phone has, so two phones of one model are not the same picture.
 */
export function PhoneFront({
  model,
  height,
  width,
  apps = [],
  className,
}: {
  model: PhoneModel | null;
  /** The most room that the drawing takes, in pixels. */
  height: number;
  width?: number;
  apps?: readonly CompatApp[];
  className?: string;
}) {
  const front = model?.front ?? PLAIN;
  const scale = Math.min(
    height / front.height,
    (width ?? Number.POSITIVE_INFINITY) / front.width,
  );
  return (
    <span
      aria-hidden="true"
      className={cn("phone-front relative block shrink-0", className)}
      // Whole pixels: an edge of one pixel does not survive half of one.
      style={{
        width: Math.round(front.width * scale),
        height: Math.round(front.height * scale),
      }}
    >
      <Slab front={front} scale={scale} />
      <Glass front={front} scale={scale} apps={apps} />
    </span>
  );
}

/** How tall a model is next to the others, for a row of fronts. */
export function frontSize(model: PhoneModel | null): {
  width: number;
  height: number;
} {
  const { width, height } = model?.front ?? PLAIN;
  return { width, height };
}

function Slab({ front, scale }: { front: Front; scale: number }) {
  const { screen, camera } = front;
  // A line of less than a pixel disappears on the black ground.
  const rim = Math.max(1, 0.55 * scale) / scale;
  return (
    <svg
      viewBox={`0 0 ${front.width} ${front.height}`}
      aria-hidden="true"
      className="absolute inset-0 size-full"
    >
      <rect
        width={front.width}
        height={front.height}
        rx={front.corner}
        fill="var(--phone-body)"
      />
      <rect
        x={rim}
        y={rim}
        width={front.width - 2 * rim}
        height={front.height - 2 * rim}
        rx={Math.max(0, front.corner - rim)}
        fill="var(--phone-frame)"
      />
      <rect
        x={screen.x}
        y={screen.y}
        width={screen.width}
        height={screen.height}
        rx={screen.corner}
        fill="var(--phone-glass)"
      />
      {camera ? <Camera camera={camera} top={screen.y} /> : null}
    </svg>
  );
}

function Camera({
  camera,
  top,
}: {
  camera: NonNullable<Front["camera"]>;
  top: number;
}) {
  const { x, y, width, height } = camera;
  if (camera.shape === "drop") {
    // The glass runs around it down from the edge.
    const half = width / 2;
    const low = y + height / 2;
    return (
      <path
        d={`M${x - width} ${top}C${x - half} ${top} ${x - half} ${low} ${x} ${low}S${x + half} ${top} ${x + width} ${top}Z`}
        fill="var(--phone-frame)"
      />
    );
  }
  return (
    <rect
      x={x - width / 2}
      y={y - height / 2}
      width={width}
      height={height}
      rx={Math.min(width, height) / 2}
      fill="var(--phone-camera)"
    />
  );
}

function Glass({
  front,
  scale,
  apps,
}: {
  front: Front;
  scale: number;
  apps: readonly CompatApp[];
}) {
  const id = useId();
  const { screen, camera } = front;
  const [width, height] = [screen.width * scale, screen.height * scale];
  const columns = Math.max(COLUMNS, Math.min(8, Math.round(screen.width / 16)));
  const side = width * 0.075;
  const gap = width * (0.34 / columns);
  const icon = (width - 2 * side - gap * (columns - 1)) / columns;
  if (icon < SMALLEST_ICON || apps.length === 0) return null;
  const below = camera
    ? (camera.y + camera.height / 2 - screen.y) * scale + icon * 0.45
    : icon * 0.6;
  const line = icon + gap * 1.15;
  const rows = Math.max(1, Math.floor((height - below - icon * 0.5) / line));
  return (
    <span
      className="absolute grid content-start overflow-hidden"
      style={{
        left: screen.x * scale,
        top: screen.y * scale,
        width,
        height,
        padding: `${below}px ${side}px 0`,
        gridTemplateColumns: `repeat(${columns}, ${icon}px)`,
        gap: `${line - icon}px ${gap}px`,
      }}
    >
      {apps.slice(0, rows * columns).map((app) =>
        app.icon ? (
          <img
            key={`${id}${app.id}`}
            src={app.icon}
            alt=""
            draggable={false}
            className="block object-cover"
            style={{ width: icon, height: icon, borderRadius: icon * 0.24 }}
          />
        ) : (
          <span
            key={`${id}${app.id}`}
            className="phone-letter font-display grid place-items-center leading-none"
            style={{
              width: icon,
              height: icon,
              borderRadius: icon * 0.24,
              fontSize: icon * 0.55,
            }}
          >
            {firstLetter(app.name)}
          </span>
        ),
      )}
    </span>
  );
}

/** The place of a phone that is not there yet: dashed, as all that is absent. */
export function EmptyFront({
  height,
  className,
  children,
}: {
  height: number;
  className?: string;
  children?: React.ReactNode;
}) {
  const scale = height / PLAIN.height;
  const width = PLAIN.width * scale;
  return (
    <span
      aria-hidden="true"
      className={cn(
        "text-muted relative grid shrink-0 place-items-center",
        className,
      )}
      style={{ width, height }}
    >
      <svg
        viewBox={`0 0 ${width} ${height}`}
        aria-hidden="true"
        className="absolute inset-0 size-full"
      >
        <rect
          x="1"
          y="1"
          width={width - 2}
          height={height - 2}
          rx={PLAIN.corner * scale}
          fill="none"
          stroke="currentColor"
          strokeWidth="1.5"
          strokeDasharray="5 4.5"
        />
      </svg>
      {children}
    </span>
  );
}
