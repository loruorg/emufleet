"use client";

import type { CSSProperties, ReactNode } from "react";
import { useTranslation } from "react-i18next";

import { keyLabel, padLabel } from "@/components/keymap/model";
import { cn } from "@/lib/utils";
import type { Control } from "@/types/keymap";

/**
 * How a control shows on the screen: white on dark glass, with its key. The
 * same marks are the hints while playing and the handles in the editor.
 */

/** The one glass every mark sits on. */
export const GLASS = "bg-black/60 text-white backdrop-blur-sm";

export function at(x: number, y: number): CSSProperties {
  return { left: `${x * 100}%`, top: `${y * 100}%` };
}

/** A chip's center, kept far enough from each edge that the chip shows whole. */
export function inside(x: number, y: number): CSSProperties {
  return {
    left: `clamp(2rem, ${x * 100}%, calc(100% - 2rem))`,
    top: `clamp(1rem, ${y * 100}%, calc(100% - 1rem))`,
  };
}

/** A round chip centred on a point. */
export function Chip({
  x,
  y,
  children,
  selected = false,
  className,
}: {
  x: number;
  y: number;
  children: ReactNode;
  selected?: boolean;
  className?: string;
}) {
  return (
    <span className={cn(chipClass(selected), className)} style={inside(x, y)}>
      {children}
    </span>
  );
}

/** The look of a chip; place it with {@link inside}. */
export function chipClass(selected = false): string {
  return cn(
    GLASS,
    "font-data absolute flex h-7 min-w-7 -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full px-2 text-xs leading-none whitespace-nowrap",
    selected && "ring-2 ring-white",
  );
}

/**
 * The smallest ring diameter. A small radius on a narrow window still shows a
 * ring that its four keys fit around.
 */
const MIN_RING = "4.5rem";

/** A circle of `radius` screen widths around a point. */
export function Ring({
  x,
  y,
  radius,
  selected = false,
}: {
  x: number;
  y: number;
  radius: number;
  selected?: boolean;
}) {
  return (
    <span
      aria-hidden="true"
      className={cn(
        "absolute aspect-square -translate-x-1/2 -translate-y-1/2 rounded-full bg-black/25",
        selected ? "ring-2 ring-white" : "ring-1 ring-white/70",
      )}
      style={{ ...at(x, y), width: `max(${MIN_RING}, ${radius * 200}cqw)` }}
    />
  );
}

/** The text a control's chip shows. */
export function useControlLabel(): (control: Control) => string {
  const { t } = useTranslation();
  return (control) => {
    if (control.kind === "fire") {
      return control.key ? keyLabel(control.key) : t("keymap.hint.click");
    }
    if (control.kind === "joystick") return "";
    const key = keyLabel(control.key) || padLabel(control.pad);
    if (control.kind === "aim") return `${t("keymap.kind.aim")} ${key}`.trim();
    return key || "·";
  };
}

/** The four keys of a joystick, on the ring's edge. */
export function JoystickKeys({
  control,
}: {
  control: Extract<Control, { kind: "joystick" }>;
}) {
  // The same radius as the ring, with its minimum, in container widths.
  const r = `max(${MIN_RING} / 2, ${control.radius * 100}cqw)`;
  const x = `${control.x * 100}%`;
  const y = `${control.y * 100}%`;
  const marks: [string, CSSProperties][] = [
    [control.up, { left: x, top: `calc(${y} - ${r})` }],
    [control.down, { left: x, top: `calc(${y} + ${r})` }],
    [control.left, { left: `calc(${x} - ${r})`, top: y }],
    [control.right, { left: `calc(${x} + ${r})`, top: y }],
  ];
  return (
    <>
      {marks.map(([code, style]) => (
        <span
          key={code}
          className={cn(
            GLASS,
            "font-data absolute flex h-5 min-w-5 -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full px-1 text-[0.625rem] leading-none",
          )}
          style={style}
        >
          {keyLabel(code)}
        </span>
      ))}
    </>
  );
}
