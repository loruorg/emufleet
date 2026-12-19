"use client";

import { useTranslation } from "react-i18next";

import type { RouteCheck } from "@/types/egress";

const W = 320;
const H = 72;
const TOP = 14;
const BASE = 56;
/** The history the backend keeps; the plot always has room for all of it. */
const SLOTS = 20;
const STEP = W / (SLOTS - 1);

/**
 * Check latency over time, newest at the right: a line through the checks
 * that answered, and a cross on the floor for each one that failed. The
 * scale runs from zero to the slowest answer, which is labelled.
 */
export function LatencySparkline({ history }: { history: RouteCheck[] }) {
  const { t } = useTranslation();
  // The backend sends newest first; the plot reads left to right in time.
  const checks = history.slice(0, SLOTS).reverse();
  const answered = checks.filter(
    (check) => check.ok && check.latencyMs !== null,
  );
  const top = Math.max(100, ...answered.map((check) => check.latencyMs ?? 0));
  const first = SLOTS - checks.length;
  const x = (index: number) => (first + index) * STEP;
  const y = (ms: number) => BASE - (ms / top) * (BASE - TOP);

  // A run of answered checks is one line; a failure breaks it.
  const runs: string[] = [];
  let run: string[] = [];
  checks.forEach((check, index) => {
    if (check.ok && check.latencyMs !== null) {
      run.push(`${x(index).toFixed(1)},${y(check.latencyMs).toFixed(1)}`);
    } else {
      if (run.length > 1) runs.push(run.join(" "));
      run = [];
    }
  });
  if (run.length > 1) runs.push(run.join(" "));

  const failures = checks.filter((check) => !check.ok).length;
  const label = t("routes.history.label", {
    count: checks.length,
    failures,
    slowest: Math.round(top),
  });
  const newest = checks.at(-1);

  return (
    <svg
      viewBox={`-6 0 ${W + 12} ${H}`}
      className="text-ink block h-auto w-full"
      role="img"
      aria-label={label}
    >
      <path d={`M0 ${TOP}H${W}`} stroke="var(--track)" strokeDasharray="2 4" />
      <path d={`M0 ${BASE}H${W}`} stroke="var(--faint)" />
      {Array.from({ length: SLOTS }, (_, slot) => (
        <path
          // Fixed slots: the position is the identity.
          key={slot}
          d={`M${slot * STEP} ${BASE}v3`}
          stroke="var(--track)"
        />
      ))}
      <text
        x="0"
        y={TOP - 4}
        className="font-data fill-[var(--muted)] text-[9px]"
      >
        {`${Math.round(top)} ms`}
      </text>
      <text
        x="0"
        y={H - 2}
        className="font-data fill-[var(--muted)] text-[9px]"
      >
        {t("routes.history.older")}
      </text>
      <text
        x={W}
        y={H - 2}
        textAnchor="end"
        className="font-data fill-[var(--muted)] text-[9px]"
      >
        {t("routes.history.newer")}
      </text>

      {runs.map((points) => (
        <polyline
          key={points}
          points={points}
          fill="none"
          stroke="currentColor"
          strokeWidth="1.5"
          strokeLinejoin="round"
          strokeLinecap="round"
        />
      ))}

      {checks.map((check, index) =>
        check.ok && check.latencyMs === null ? null : check.ok &&
          check.latencyMs !== null ? (
          <circle
            key={check.at}
            cx={x(index)}
            cy={y(check.latencyMs)}
            r={check === newest ? 3 : 2}
            fill={check === newest ? "var(--panel)" : "currentColor"}
            stroke="currentColor"
            strokeWidth={check === newest ? 1.5 : 0}
            className={check === newest ? "route-tick" : undefined}
          />
        ) : (
          <path
            key={check.at}
            d={`M${x(index) - 3.5} ${BASE - 3.5}l7 7m0-7-7 7`}
            stroke="currentColor"
            strokeWidth="1.5"
            strokeLinecap="round"
            className={check === newest ? "route-tick" : undefined}
          />
        ),
      )}
    </svg>
  );
}
