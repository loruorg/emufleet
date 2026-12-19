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
      style={{ ...at(x, y), width: `${radius * 200}%` }}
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

/** The four keys of a joystick, around its ring. */
export function JoystickKeys({
  control,
}: {
  control: Extract<Control, { kind: "joystick" }>;
}) {
  // Inside the ring: from the center, 60% of the radius toward each side.
  const r = control.radius * 0.6;
  const ry = `calc(${control.radius * 0.6 * 100}cqw)`;
  const marks: [string, CSSProperties][] = [
    [
      control.up,
      { left: `${control.x * 100}%`, top: `calc(${control.y * 100}% - ${ry})` },
    ],
    [
      control.down,
      { left: `${control.x * 100}%`, top: `calc(${control.y * 100}% + ${ry})` },
    ],
    [
      control.left,
      { left: `${(control.x - r) * 100}%`, top: `${control.y * 100}%` },
    ],
    [
      control.right,
      { left: `${(control.x + r) * 100}%`, top: `${control.y * 100}%` },
    ],
  ];
  return (
    <>
      {marks.map(([code, style]) => (
        <span
          key={code}
          className="font-data absolute -translate-x-1/2 -translate-y-1/2 text-xs leading-none text-white"
          style={style}
        >
          {keyLabel(code)}
        </span>
      ))}
    </>
  );
}
