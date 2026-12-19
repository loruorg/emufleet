"use client";

/**
 * The instrument that sits beside the log, and the filter controls.
 *
 * A line arriving is not worth a transition — thousands a second would be a
 * strobe — so nothing per line moves, and the RATE does instead: a trace of
 * lines per second that steps left as each second lands, and a counter that
 * counts rather than jumps. The motion is the data rate.
 */

import type { TFunction } from "i18next";
import { useCallback, useEffect, useRef, useState } from "react";

import { Segmented, TextInput } from "@/components/inspector/kit";
import { applyLogcatFilter, readLogcat } from "@/hooks/use-logcat";
import { useAnimatedNumber, useTraceBuffer } from "@/lib/motion";
import { cn } from "@/lib/utils";
import type { FilterRequest, LogcatStatus, LogLevelLetter } from "@/types/logs";

const LEVELS: (LogLevelLetter | "")[] = ["", "V", "D", "I", "W", "E"];

/* -------------------------------------------------------------------------
 * The filter
 * ---------------------------------------------------------------------- */

export interface FilterFields {
  level: LogLevelLetter | "";
  search: string;
  tag: string;
  /** A package to follow, also across restarts of its process. */
  pkg: string;
}

const EMPTY_FILTER: FilterFields = { level: "", search: "", tag: "", pkg: "" };

function toRequest(fields: FilterFields): FilterRequest {
  return {
    min_level: fields.level === "" ? null : fields.level,
    tags: fields.tag.trim().length > 0 ? [fields.tag.trim()] : [],
    packages: fields.pkg.trim().length > 0 ? [fields.pkg.trim()] : [],
    search: fields.search.trim().length > 0 ? fields.search.trim() : null,
    include_structural: true,
  };
}

const LETTERS = new Set<string>(["V", "D", "I", "W", "E", "F", "S"]);

/** The fields that show a filter the session already has. */
function fromRequest(request: FilterRequest): FilterFields {
  const letter = (request.min_level ?? "").toUpperCase();
  return {
    level: LETTERS.has(letter) ? (letter as LogLevelLetter) : "",
    search: request.search ?? "",
    tag: request.tags?.[0] ?? "",
    pkg: request.packages?.[0] ?? "",
  };
}

/**
 * Filter fields with the round trip debounced.
 *
 * `set_logcat_filter` re-runs the whole ring buffer, so firing it on every
 * keystroke would rebuild a twenty-thousand-line view six times a word. The
 * fields themselves are never debounced: what the user typed is on screen the
 * same frame.
 *
 * The fields start from the filter the session has, so a screen that opens
 * again shows the filter that is in effect.
 */
export function useFilterFields(deviceId: string | null) {
  const [fields, setFields] = useState<FilterFields>(() =>
    deviceId ? fromRequest(readLogcat(deviceId).filter) : EMPTY_FILTER,
  );
  const timer = useRef<number | null>(null);

  const update = useCallback(
    (next: Partial<FilterFields>, immediate = false) => {
      setFields((previous) => {
        const merged = { ...previous, ...next };
        if (timer.current !== null) window.clearTimeout(timer.current);
        if (!deviceId) return merged;
        const send = () => void applyLogcatFilter(deviceId, toRequest(merged));
        if (immediate) send();
        else timer.current = window.setTimeout(send, 220);
        return merged;
      });
    },
    [deviceId],
  );

  useEffect(
    () => () => {
      if (timer.current !== null) window.clearTimeout(timer.current);
    },
    [],
  );

  return { fields, update };
}

/* -------------------------------------------------------------------------
 * The rate
 * ---------------------------------------------------------------------- */

const TRACE_SAMPLES = 24;
const TRACE_W = 240;
const TRACE_H = 44;

/**
 * Lines per second as a stepped trace, newest on the right. Each arrival adds
 * one step, so a busy device draws a cliff and a quiet one a flat line. The
 * scale decays slowly from its peak, so a burst stays readable after it ends.
 */
export function RateTrace({
  rate,
  arrival,
  status,
  viewLines,
  live,
  t,
  className,
}: {
  rate: number;
  arrival: number;
  status: LogcatStatus | null;
  viewLines: number;
  live: boolean;
  t: TFunction;
  className?: string;
}) {
  const peak = useRef(1);
  peak.current = Math.max(peak.current * 0.985, rate, 1);
  const samples = useTraceBuffer(rate / peak.current, TRACE_SAMPLES, arrival);
  const lines = useAnimatedNumber(viewLines);

  const step = TRACE_W / (TRACE_SAMPLES - 1);
  const offset = TRACE_SAMPLES - samples.length;
  const y = (value: number) =>
    (TRACE_H - 2 - Math.max(0, Math.min(1, value)) * (TRACE_H - 6)).toFixed(1);
  let path = "";
  samples.forEach((sample, index) => {
    const x = ((offset + index) * step).toFixed(1);
    path +=
      index === 0 ? `M${x} ${y(sample.value)}` : `H${x}V${y(sample.value)}`;
  });

  return (
    <div className={cn("flex w-full min-w-0 flex-col gap-2", className)}>
      <svg
        viewBox={`0 0 ${TRACE_W} ${TRACE_H}`}
        preserveAspectRatio="none"
        className="text-ink block h-11 w-full"
        aria-hidden="true"
      >
        <path
          d={`M0 ${TRACE_H - 1}H${TRACE_W}`}
          stroke="var(--track)"
          strokeWidth="1.5"
          vectorEffect="non-scaling-stroke"
        />
        {path ? (
          <path
            d={path}
            fill="none"
            stroke={live ? "currentColor" : "var(--muted)"}
            strokeWidth="1.5"
            strokeLinejoin="round"
            vectorEffect="non-scaling-stroke"
          />
        ) : null}
      </svg>
      <div className="flex items-baseline justify-between gap-3">
        <span
          key={rate}
          className="tick-in font-data text-ink inline-block text-base"
        >
          {t("inspectorApps.logcat.rate", { rate })}
        </span>
        <span
          className="font-data text-muted text-xs"
          title={
            status
              ? t("inspectorApps.logcat.buffered", {
                  buffered: status.buffered,
                  capacity: status.capacity,
                })
              : undefined
          }
        >
          {t("inspectorApps.logcat.lines", { count: Number(lines) })}
        </span>
      </div>
    </div>
  );
}

/* -------------------------------------------------------------------------
 * The level picker
 * ---------------------------------------------------------------------- */

export function LevelChoice({
  value,
  onChange,
  t,
}: {
  value: LogLevelLetter | "";
  onChange: (next: LogLevelLetter | "") => void;
  t: TFunction;
}) {
  return (
    <Segmented<LogLevelLetter | "">
      label={t("inspectorApps.logcat.minLevel")}
      value={value}
      onChange={onChange}
      options={LEVELS.map((letter) => ({
        value: letter,
        label: letter === "" ? t("inspectorApps.logcat.anyShort") : letter,
      }))}
    />
  );
}

/* -------------------------------------------------------------------------
 * The search field
 * ---------------------------------------------------------------------- */

export function LogSearch({
  value,
  onChange,
  placeholder,
  className,
}: {
  value: string;
  onChange: (next: string) => void;
  placeholder: string;
  className?: string;
}) {
  return (
    <TextInput
      type="search"
      value={value}
      spellCheck={false}
      autoComplete="off"
      autoCapitalize="off"
      aria-label={placeholder}
      placeholder={placeholder}
      onChange={(event) => onChange(event.target.value)}
      className={className}
    />
  );
}
