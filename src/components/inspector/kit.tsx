"use client";

/**
 * The parts every device section is built from, in the phone grammar.
 *
 * A section renders inside one rounded card that the device screen owns. The
 * inside of that card reads like a phone settings card: a figure on top that
 * draws the state, then rows that run edge to edge, then the actions. Every
 * control is at least 44px tall. Values are in the data face; labels are not.
 *
 * Motion lives in `src/styles/sections.css` and is CSS first: each element's
 * resting style is the finished state, so nothing waits on a frame loop to
 * become visible, and reduced motion turns each animation off there.
 */

import {
  type CSSProperties,
  forwardRef,
  type KeyboardEvent,
  type ReactNode,
  useCallback,
  useEffect,
  useState,
} from "react";
import { useTranslation } from "react-i18next";

import { Check, Copy, Icon, type IconName } from "@/components/icons";
import { RoundButton } from "@/components/phone/screen";
import { cn } from "@/lib/utils";

/* -------------------------------------------------------------------------
 * Structure
 * ---------------------------------------------------------------------- */

/** The root of every section body. Blocks stack with one rhythm. */
export function Body({
  children,
  className,
}: {
  children: ReactNode;
  className?: string;
}) {
  return <div className={cn("sec-body", className)}>{children}</div>;
}

/** The drawing at the top of a section: the state, shown rather than listed. */
export function Figure({
  children,
  caption,
  className,
}: {
  children: ReactNode;
  /** One short line under the drawing. */
  caption?: ReactNode;
  className?: string;
}) {
  return (
    <figure
      className={cn("flex min-w-0 flex-col items-center gap-2", className)}
    >
      {children}
      {caption ? (
        <figcaption className="text-muted text-center text-xs text-pretty">
          {caption}
        </figcaption>
      ) : null}
    </figure>
  );
}

/** The title of a row list inside the card, in the same voice as a group title. */
export function Caption({
  children,
  aside,
}: {
  children: ReactNode;
  /** A count or a state, right-aligned, in the data face. */
  aside?: ReactNode;
}) {
  return (
    <div className="sec-caption flex items-baseline justify-between gap-3">
      <h4 className="text-muted text-xs font-medium tracking-[0.06em] uppercase">
        {children}
      </h4>
      {aside ? (
        <span className="font-data text-muted shrink-0 text-xs">{aside}</span>
      ) : null}
    </div>
  );
}

/**
 * Rows that run to the card's edges, hairline between each. Put phone `Row`s,
 * `Fact`s or any `.group-row` element inside.
 */
export function Rows({
  children,
  label,
  className,
}: {
  children: ReactNode;
  /** Accessible name when the list stands for one thing. */
  label?: string;
  className?: string;
}) {
  if (label) {
    return (
      <div
        role="group"
        aria-label={label}
        className={cn("sec-rows", className)}
      >
        {children}
      </div>
    );
  }
  return <div className={cn("sec-rows", className)}>{children}</div>;
}

/**
 * A read-only fact on a row: name on the left, value on the right in the data
 * face, and a copy control when the value is something people paste.
 */
export function Fact({
  label,
  value,
  title,
  copy,
  muted = false,
}: {
  label: ReactNode;
  value: ReactNode;
  /** The full value, when `value` is shortened. */
  title?: string;
  /** The text to copy. Adds a copy control. */
  copy?: string;
  muted?: boolean;
}) {
  return (
    <div className="group-row flex min-h-12 items-center gap-3 px-4 py-2">
      <span className="text-ink min-w-0 shrink-0 text-base leading-5">
        {label}
      </span>
      <span
        title={title}
        className={cn(
          "font-data min-w-0 flex-1 truncate text-right text-sm",
          muted ? "text-faint" : "text-muted",
        )}
      >
        {value}
      </span>
      {copy !== undefined ? <CopyButton value={copy} /> : null}
    </div>
  );
}

/** Copies a value and answers with a check for a beat. */
export function CopyButton({
  value,
  className,
}: {
  value: string;
  className?: string;
}) {
  const { t } = useTranslation();
  const [state, setState] = useState<"idle" | "done" | "failed">("idle");

  const copy = useCallback(async () => {
    try {
      await navigator.clipboard.writeText(value);
      setState("done");
    } catch {
      setState("failed");
    }
  }, [value]);

  useEffect(() => {
    if (state === "idle") return;
    const id = window.setTimeout(() => setState("idle"), 1400);
    return () => window.clearTimeout(id);
  }, [state]);

  const label =
    state === "done"
      ? t("sections.copied")
      : state === "failed"
        ? t("sections.copyFailed")
        : t("sections.copy", { value });

  return (
    <RoundButton
      label={label}
      onClick={() => void copy()}
      className={cn("text-muted hover:text-ink -my-1 -mr-2 size-11", className)}
    >
      {state === "done" ? (
        <Check key="done" className="sec-confirm size-[18px]" />
      ) : (
        <Copy className="size-[18px]" />
      )}
    </RoundButton>
  );
}

/** A labelled control with room for a hint or its own error, stacked. */
export function Field({
  label,
  htmlFor,
  hint,
  error,
  aside,
  children,
  className,
}: {
  label: ReactNode;
  htmlFor?: string;
  hint?: ReactNode;
  error?: string | null;
  /** Right of the label: a limit, a unit, a live count. */
  aside?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <div className={cn("flex min-w-0 flex-col gap-1.5", className)}>
      <div className="flex items-baseline justify-between gap-3 px-1">
        <label htmlFor={htmlFor} className="text-muted text-xs font-medium">
          {label}
        </label>
        {aside ? (
          <span className="font-data text-faint shrink-0 text-xs">{aside}</span>
        ) : null}
      </div>
      {children}
      {error ? (
        <p
          role="alert"
          className="px-1 text-xs text-pretty"
          style={{ color: "var(--error-ink)" }}
        >
          {error}
        </p>
      ) : hint ? (
        <div className="text-muted px-1 text-xs text-pretty">{hint}</div>
      ) : null}
    </div>
  );
}

/** Buttons at the foot of a section. `fill` makes each one share the width. */
export function Actions({
  children,
  fill = false,
  className,
}: {
  children: ReactNode;
  fill?: boolean;
  className?: string;
}) {
  return (
    <div
      className={cn(
        "flex flex-wrap items-center gap-2",
        fill && "[&>*]:min-w-0 [&>*]:flex-1",
        className,
      )}
    >
      {children}
    </div>
  );
}

/* -------------------------------------------------------------------------
 * Entry
 * ---------------------------------------------------------------------- */

/** A 44px text field in a well. `data` sets it in the data face. */
export const TextInput = forwardRef<
  HTMLInputElement,
  React.InputHTMLAttributes<HTMLInputElement> & { data?: boolean }
>(function TextInput({ className, data = false, ...props }, ref) {
  return (
    <input
      ref={ref}
      {...props}
      className={cn("sec-input", data && "font-data text-sm", className)}
    />
  );
});

interface PickOption<T extends string> {
  value: T;
  label: string;
  disabled?: boolean;
}

/** A native select at the end of a row: the value, then an up-down mark. */
export function RowPicker<T extends string>({
  value,
  options,
  onChange,
  label,
  disabled,
  data = false,
}: {
  value: T;
  options: readonly PickOption<T>[];
  onChange: (next: T) => void;
  label: string;
  disabled?: boolean;
  data?: boolean;
}) {
  return (
    <select
      aria-label={label}
      value={value}
      disabled={disabled}
      onChange={(event) => onChange(event.target.value as T)}
      className={cn("sec-pick shrink-0", data && "font-data text-sm")}
    >
      {options.map((option) => (
        <option
          key={option.value}
          value={option.value}
          disabled={option.disabled}
        >
          {option.label}
        </option>
      ))}
    </select>
  );
}

interface SegmentOption<T extends string> {
  value: T;
  label: string;
  icon?: IconName;
  disabled?: boolean;
}

/**
 * Two to four exclusive options on one rounded track. The thumb slides to the
 * chosen option; the label colour carries the choice even when it does not.
 */
export function Segmented<T extends string>({
  value,
  options,
  onChange,
  label,
  disabled = false,
  className,
}: {
  value: T | null;
  options: readonly SegmentOption<T>[];
  onChange: (next: T) => void;
  label: string;
  disabled?: boolean;
  className?: string;
}) {
  const index = options.findIndex((option) => option.value === value);

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (disabled) return;
    const step =
      event.key === "ArrowRight" || event.key === "ArrowDown"
        ? 1
        : event.key === "ArrowLeft" || event.key === "ArrowUp"
          ? -1
          : 0;
    if (step === 0) return;
    event.preventDefault();
    const usable = options.filter((option) => !option.disabled);
    if (usable.length === 0) return;
    const at = usable.findIndex((option) => option.value === value);
    const next = usable[(at + step + usable.length) % usable.length];
    onChange(next.value);
    const group = event.currentTarget;
    window.requestAnimationFrame(() => {
      group
        .querySelector<HTMLButtonElement>(`[data-value="${next.value}"]`)
        ?.focus();
    });
  };

  return (
    <div
      role="radiogroup"
      aria-label={label}
      aria-disabled={disabled || undefined}
      onKeyDown={onKeyDown}
      className={cn("sec-seg", className)}
      style={
        {
          "--seg-count": options.length,
          "--seg-index": Math.max(index, 0),
        } as CSSProperties
      }
    >
      {index >= 0 ? (
        <span aria-hidden="true" className="sec-seg-thumb" />
      ) : null}
      {options.map((option, at) => {
        const active = at === index;
        return (
          <button
            key={option.value}
            type="button"
            role="radio"
            aria-checked={active}
            data-value={option.value}
            tabIndex={active || (index < 0 && at === 0) ? 0 : -1}
            disabled={disabled || option.disabled}
            onClick={() => onChange(option.value)}
            className="sec-seg-option"
          >
            {option.icon ? (
              <Icon name={option.icon} className="size-4 shrink-0" />
            ) : null}
            <span className="truncate">{option.label}</span>
          </button>
        );
      })}
    </div>
  );
}

/** A range with a 28px thumb on a 44px hit line. The fill is the value. */
export function Range({
  value,
  min,
  max,
  step = 1,
  onChange,
  onCommit,
  label,
  valueText,
  disabled,
  id,
}: {
  value: number;
  min: number;
  max: number;
  step?: number;
  onChange: (next: number) => void;
  /** Called once the thumb is released, for writes that should not stream. */
  onCommit?: (next: number) => void;
  label: string;
  valueText?: string;
  disabled?: boolean;
  id?: string;
}) {
  const fill = max > min ? ((value - min) / (max - min)) * 100 : 0;
  return (
    <input
      id={id}
      type="range"
      aria-label={label}
      aria-valuetext={valueText}
      min={min}
      max={max}
      step={step}
      value={value}
      disabled={disabled}
      onChange={(event) => onChange(Number(event.target.value))}
      onPointerUp={(event) =>
        onCommit?.(Number((event.target as HTMLInputElement).value))
      }
      onKeyUp={(event) =>
        onCommit?.(Number((event.target as HTMLInputElement).value))
      }
      className="sec-range"
      style={
        { "--fill": `${Math.max(0, Math.min(100, fill))}%` } as CSSProperties
      }
    />
  );
}

/* -------------------------------------------------------------------------
 * Instruments
 * ---------------------------------------------------------------------- */

/** A rounded progress bar. `null` sweeps while the length is unknown. */
export function Meter({
  value,
  label,
  className,
}: {
  /** 0…1, or `null` for "running, length unknown". */
  value: number | null;
  label?: string;
  className?: string;
}) {
  const fraction = value === null ? 0 : Math.max(0, Math.min(1, value));
  return (
    <span
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={value === null ? undefined : Math.round(fraction * 100)}
      data-indeterminate={value === null ? "" : undefined}
      className={cn("sec-meter", className)}
    >
      <span
        className="sec-meter-fill"
        style={{ "--fill": `${fraction * 100}%` } as CSSProperties}
      />
    </span>
  );
}

const RING_R = 18;
const RING_C = 2 * Math.PI * RING_R;

/** Circular progress. `null` turns a short arc while the length is unknown. */
export function Ring({
  value,
  size = 44,
  label,
  children,
}: {
  value: number | null;
  size?: number;
  label?: string;
  /** Centred in the ring: a count, a mark. */
  children?: ReactNode;
}) {
  const fraction = value === null ? 0 : Math.max(0, Math.min(1, value));
  return (
    <span
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={value === null ? undefined : Math.round(fraction * 100)}
      className="text-ink relative grid shrink-0 place-items-center"
      style={{ width: size, height: size }}
    >
      <svg
        viewBox="0 0 44 44"
        className="absolute inset-0 size-full -rotate-90"
        aria-hidden="true"
      >
        <circle
          cx="22"
          cy="22"
          r={RING_R}
          fill="none"
          stroke="var(--track)"
          strokeWidth="3"
        />
        {value === null ? (
          <circle
            cx="22"
            cy="22"
            r={RING_R}
            fill="none"
            stroke="currentColor"
            strokeWidth="3"
            strokeLinecap="round"
            strokeDasharray={`${RING_C * 0.22} ${RING_C * 0.78}`}
            className="sec-ring-spin"
          />
        ) : (
          <circle
            cx="22"
            cy="22"
            r={RING_R}
            fill="none"
            stroke="currentColor"
            strokeWidth="3"
            strokeLinecap="round"
            strokeDasharray={RING_C}
            strokeDashoffset={RING_C * (1 - fraction)}
            className="sec-ring-arc"
          />
        )}
      </svg>
      {children ? (
        <span className="font-data relative text-[0.625rem] leading-none">
          {children}
        </span>
      ) : null}
    </span>
  );
}

/**
 * Signal strength as bars that step: each bar lights a beat after the one
 * below it, so a change in level reads as a climb or a fall.
 */
export function SignalBars({
  level,
  max = 4,
  size = 28,
  label,
  className,
}: {
  /** 0…max. `null` draws every bar empty with a strike: no signal reading. */
  level: number | null;
  max?: number;
  size?: number;
  label?: string;
  className?: string;
}) {
  const gap = 2;
  const width = (24 - gap * (max - 1)) / max;
  return (
    <svg
      viewBox="0 0 24 24"
      width={size}
      height={size}
      role={label ? "img" : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
      className={cn("text-ink shrink-0", className)}
    >
      {Array.from({ length: max }, (_, i) => {
        const height = 6 + ((24 - 6) * (i + 1)) / max;
        return (
          <rect
            key={i}
            x={i * (width + gap)}
            y={24 - height}
            width={width}
            height={height}
            rx={Math.min(1.5, width / 3)}
            className="sec-bar"
            data-on={level !== null && level > i}
            style={{ "--i": i } as CSSProperties}
          />
        );
      })}
      {level === null ? (
        <path
          d="M2 22 22 2"
          stroke="currentColor"
          strokeWidth="1.5"
          strokeLinecap="round"
        />
      ) : null}
    </svg>
  );
}

/* Dial geometry: a 240 degree arc, open at the bottom, centred at (50, 50). */
const DIAL_R = 38;
const DIAL_SWEEP = 240;
const DIAL_LENGTH = (DIAL_R * Math.PI * DIAL_SWEEP) / 180;

function dialPoint(angle: number, radius = DIAL_R): [number, number] {
  const rad = (angle * Math.PI) / 180;
  return [50 + radius * Math.sin(rad), 50 - radius * Math.cos(rad)];
}

const DIAL_START = dialPoint(-DIAL_SWEEP / 2);
const DIAL_END = dialPoint(DIAL_SWEEP / 2);
const DIAL_TRACK = `M ${DIAL_START[0].toFixed(2)} ${DIAL_START[1].toFixed(2)} A ${DIAL_R} ${DIAL_R} 0 1 1 ${DIAL_END[0].toFixed(2)} ${DIAL_END[1].toFixed(2)}`;

/**
 * A small live dial: the arc fills from zero (or from the minimum) to the
 * value and the needle turns with it. Driven only by the value it is given.
 */
export function Dial({
  value,
  min,
  max,
  label,
  unit,
  decimals = 1,
  size = 104,
}: {
  value: number | null;
  min: number;
  max: number;
  label: string;
  unit?: string;
  decimals?: number;
  size?: number;
}) {
  const span = max - min || 1;
  const clamp = (v: number) => Math.max(min, Math.min(max, v));
  const fraction = value === null ? 0 : (clamp(value) - min) / span;
  const zero = min < 0 && max > 0 ? (0 - min) / span : 0;
  const from = Math.min(zero, fraction);
  const to = Math.max(zero, fraction);
  const angle = -DIAL_SWEEP / 2 + DIAL_SWEEP * fraction;
  const text = value === null ? "--" : value.toFixed(decimals);

  return (
    <figure
      className="flex min-w-0 flex-col items-center"
      style={{ width: size }}
    >
      <svg
        viewBox="0 0 100 84"
        width={size}
        height={(size * 84) / 100}
        role="img"
        aria-label={`${label}: ${text}${unit ? ` ${unit}` : ""}`}
        className="text-ink block overflow-visible"
      >
        <path
          d={DIAL_TRACK}
          fill="none"
          stroke="var(--track)"
          strokeWidth="5"
          strokeLinecap="round"
        />
        {value !== null ? (
          <path
            d={DIAL_TRACK}
            fill="none"
            stroke="currentColor"
            strokeWidth="5"
            strokeLinecap="round"
            className="sec-arc"
            style={{
              strokeDasharray: `${((to - from) * DIAL_LENGTH).toFixed(2)} ${DIAL_LENGTH.toFixed(2)}`,
              strokeDashoffset: (-from * DIAL_LENGTH).toFixed(2),
            }}
          />
        ) : null}
        {zero > 0 ? (
          <line
            x1={dialPoint(-DIAL_SWEEP / 2 + DIAL_SWEEP * zero, DIAL_R - 8)[0]}
            y1={dialPoint(-DIAL_SWEEP / 2 + DIAL_SWEEP * zero, DIAL_R - 8)[1]}
            x2={dialPoint(-DIAL_SWEEP / 2 + DIAL_SWEEP * zero, DIAL_R - 4)[0]}
            y2={dialPoint(-DIAL_SWEEP / 2 + DIAL_SWEEP * zero, DIAL_R - 4)[1]}
            stroke="var(--faint)"
            strokeWidth="1.5"
            strokeLinecap="round"
          />
        ) : null}
        <g
          className="sec-needle"
          style={{
            transform: `rotate(${angle.toFixed(2)}deg)`,
            transformOrigin: "50px 50px",
          }}
        >
          <line
            x1="50"
            y1="50"
            x2="50"
            y2={50 - DIAL_R + 11}
            stroke="currentColor"
            strokeWidth="1.5"
            strokeLinecap="round"
            opacity={value === null ? 0.35 : 1}
          />
        </g>
        <circle cx="50" cy="50" r="3" fill="currentColor" />
        <text
          x="50"
          y="78"
          textAnchor="middle"
          className="font-data"
          fontSize="12"
          fill="currentColor"
        >
          {text}
        </text>
      </svg>
      <figcaption className="text-muted -mt-0.5 max-w-full truncate text-xs">
        {label}
        {unit ? <span className="text-faint"> · {unit}</span> : null}
      </figcaption>
    </figure>
  );
}
