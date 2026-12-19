"use client";

import type { IconProps } from "@/components/icons";
import { Mark } from "@/components/icons/mark";
import type { CheckForm } from "@/components/routes/model";

/* -------------------------------------------------------------------------
 * Glyphs, on the icon set's 20-unit grid
 * ---------------------------------------------------------------------- */

/** A proxy: a box that traffic passes through. */
export function ProxyGlyph(props: IconProps) {
  return (
    <Mark {...props}>
      <rect x="6.5" y="5.5" width="7" height="9" rx="2" />
      <path d="M2.5 10h4M13.5 10h4m-2-2 2 2-2 2" />
    </Mark>
  );
}

/** A VPN: a tunnel, an arch over a floor. */
export function VpnGlyph(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M3.5 16V10a6.5 6.5 0 0 1 13 0v6M2.5 16h15" />
      <path d="M7 16v-5.5a3 3 0 0 1 6 0V16" />
    </Mark>
  );
}

/** Send out: an arrow up out of a tray. */
export function ExportGlyph(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M10 12V2.5M6.5 6 10 2.5 13.5 6M3.5 12v3.5A1.5 1.5 0 0 0 5 17h10a1.5 1.5 0 0 0 1.5-1.5V12" />
    </Mark>
  );
}

/** A check: a radar ring with its sweep line. */
export function CheckGlyph(props: IconProps) {
  return (
    <Mark {...props}>
      <circle cx="10" cy="10" r="7" />
      <circle cx="10" cy="10" r="3" />
      <path d="M10 10 15 5" />
    </Mark>
  );
}

/* -------------------------------------------------------------------------
 * The check mark: the result of a route check, by form
 * ---------------------------------------------------------------------- */

const R = 5;

/**
 * Form, never hue: a solid disc answered, a struck ring failed, a dashed ring
 * was never checked. A queued check is a quiet ring with a centre dot; a
 * running one is a radar whose sweep turns until the answer lands.
 */
export function CheckMark({
  form,
  size = 14,
}: {
  form: CheckForm;
  size?: number;
}) {
  return (
    <svg
      viewBox="0 0 14 14"
      width={size}
      height={size}
      aria-hidden="true"
      className="shrink-0 overflow-visible"
    >
      {form === "ok" ? (
        <circle cx="7" cy="7" r={R} fill="currentColor" />
      ) : null}
      {form === "none" ? (
        <circle
          cx="7"
          cy="7"
          r={R}
          fill="none"
          stroke="var(--muted)"
          strokeWidth="1.4"
          strokeDasharray="2.2 1.73"
        />
      ) : null}
      {form === "failed" ? (
        <>
          <circle
            cx="7"
            cy="7"
            r={R}
            fill="none"
            stroke="currentColor"
            strokeWidth="1.6"
          />
          <path
            d="M3.5 10.5 10.5 3.5"
            stroke="currentColor"
            strokeWidth="1.6"
            strokeLinecap="round"
          />
        </>
      ) : null}
      {form === "queued" ? (
        <>
          <circle
            cx="7"
            cy="7"
            r={R}
            fill="none"
            stroke="var(--faint)"
            strokeWidth="1.6"
          />
          <circle cx="7" cy="7" r="1.4" fill="currentColor" />
        </>
      ) : null}
      {form === "checking" ? <RadarFace cx={7} cy={7} r={R} /> : null}
    </svg>
  );
}

/**
 * A radar face: a ring, a crosshair, and a wedge behind the sweep line that
 * turns while a check runs.
 */
function RadarFace({ cx, cy, r }: { cx: number; cy: number; r: number }) {
  const point = (deg: number) => {
    const rad = ((deg - 90) * Math.PI) / 180;
    return `${(cx + r * Math.cos(rad)).toFixed(2)} ${(cy + r * Math.sin(rad)).toFixed(2)}`;
  };
  return (
    <g>
      <circle
        cx={cx}
        cy={cy}
        r={r}
        fill="none"
        stroke="currentColor"
        strokeWidth="1.4"
      />
      <path
        d={`M${cx - r} ${cy}h${r * 2}M${cx} ${cy - r}v${r * 2}`}
        stroke="var(--track)"
        strokeWidth="1"
      />
      <g className="route-radar" style={{ transformOrigin: `${cx}px ${cy}px` }}>
        <path
          d={`M${cx} ${cy}L${point(-60)}A${r} ${r} 0 0 1 ${point(0)}Z`}
          fill="var(--track)"
        />
        <path
          d={`M${cx} ${cy}V${cy - r}`}
          stroke="currentColor"
          strokeWidth="1.2"
          strokeLinecap="round"
        />
      </g>
    </g>
  );
}
