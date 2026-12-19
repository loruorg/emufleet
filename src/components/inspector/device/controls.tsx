"use client";

import { type ReactNode, useEffect, useState } from "react";

import { CopyButton, TextInput } from "@/components/inspector/kit";
import { RoundButton } from "@/components/phone/screen";
import { Failure, Waiting } from "@/components/ui/states";
import { cn } from "@/lib/utils";

/**
 * The pieces the device sections add to the shared section kit.
 *
 * Everything sits inside the section card the device screen draws, so none of
 * these draws a box of its own: a fact is a row, a notice is two lines of
 * text, an entry is a well.
 */

/* -------------------------------------------------------------------------
 * Facts that do not fit on one line
 * ---------------------------------------------------------------------- */

/**
 * A fact whose value is too long to sit beside its name on a phone: a path,
 * an image line, an instance key. The value wraps under the name rather than
 * being cut, and a copy control sits on the right.
 */
export function LongFact({
  label,
  value,
  copy,
  muted = false,
}: {
  label: ReactNode;
  value: string;
  /** The text to copy. Adds a copy control. */
  copy?: string;
  muted?: boolean;
}) {
  return (
    <div className="group-row flex min-h-12 items-center gap-3 px-4 py-2.5">
      <span className="min-w-0 flex-1">
        <span className="text-ink block text-base leading-5">{label}</span>
        <span
          className={cn(
            "font-data mt-0.5 block text-sm leading-[1.125rem] break-all",
            muted ? "text-faint" : "text-muted",
          )}
        >
          {value}
        </span>
      </span>
      {copy !== undefined ? <CopyButton value={copy} /> : null}
    </div>
  );
}

/* -------------------------------------------------------------------------
 * Notices
 * ---------------------------------------------------------------------- */

/**
 * Why a section cannot act right now: the device is running, or another
 * process holds the AVD. A title in ink and one sentence, so it reads as a
 * condition rather than as help text.
 */
export function Notice({ title, detail }: { title: string; detail?: string }) {
  return (
    <div role="status" className="flex flex-col gap-1 py-0.5">
      <span className="text-ink text-sm font-medium text-pretty">{title}</span>
      {detail ? (
        <p className="text-muted text-xs text-pretty">{detail}</p>
      ) : null}
    </div>
  );
}

/* -------------------------------------------------------------------------
 * Number entry
 * ---------------------------------------------------------------------- */

/**
 * A numeric well that keeps its own text while you type.
 *
 * Committing on every keystroke is what makes the clamp readout live, so a
 * half-typed "2" really does show the API floor engaging. An unparsable entry
 * never reaches the parent: it reverts on blur.
 */
export function NumberInput({
  id,
  value,
  onChange,
  min,
  max,
  suffix,
  disabled,
  label,
}: {
  id: string;
  value: number;
  onChange: (next: number) => void;
  min: number;
  max: number;
  suffix?: string;
  disabled?: boolean;
  label: string;
}) {
  const [text, setText] = useState(() => String(value));
  const [editing, setEditing] = useState(false);

  useEffect(() => {
    if (!editing) setText(String(value));
  }, [value, editing]);

  return (
    <div className="relative min-w-0 flex-1">
      <TextInput
        id={id}
        data
        aria-label={label}
        inputMode="numeric"
        value={text}
        disabled={disabled}
        className={suffix ? "pr-12" : undefined}
        onFocus={() => setEditing(true)}
        onChange={(event) => {
          const next = event.target.value;
          setText(next);
          const parsed = Number.parseInt(next, 10);
          if (Number.isFinite(parsed)) onChange(parsed);
        }}
        onBlur={() => {
          setEditing(false);
          const parsed = Number.parseInt(text, 10);
          const settled = Number.isFinite(parsed)
            ? Math.min(Math.max(parsed, min), max)
            : value;
          setText(String(settled));
          if (settled !== value) onChange(settled);
        }}
      />
      {suffix ? (
        <span
          aria-hidden="true"
          className={cn(
            "text-muted pointer-events-none absolute top-1/2 right-3.5 -translate-y-1/2 text-sm",
            disabled && "opacity-(--disabled)",
          )}
        >
          {suffix}
        </span>
      ) : null}
    </div>
  );
}

/**
 * Minus, the value, plus. For a small whole number with a known range, where
 * two taps beat a keyboard on a phone.
 */
export function Stepper({
  value,
  min,
  max,
  onChange,
  label,
  decreaseLabel,
  increaseLabel,
  disabled,
}: {
  value: number;
  min: number;
  max: number;
  onChange: (next: number) => void;
  label: string;
  decreaseLabel: string;
  increaseLabel: string;
  disabled?: boolean;
}) {
  return (
    <div
      role="group"
      aria-label={label}
      className="-mr-2 flex shrink-0 items-center"
    >
      <RoundButton
        label={decreaseLabel}
        disabled={disabled || value <= min}
        onClick={() => onChange(Math.max(min, Math.min(max, value - 1)))}
        className="size-11"
      >
        <StepMark />
      </RoundButton>
      <span
        aria-live="polite"
        className={cn(
          "font-data text-ink min-w-8 text-center text-base",
          disabled && "opacity-(--disabled)",
        )}
      >
        <span key={value} className="tick-in inline-block">
          {value}
        </span>
      </span>
      <RoundButton
        label={increaseLabel}
        disabled={disabled || value >= max}
        onClick={() => onChange(Math.min(max, Math.max(min, value + 1)))}
        className="size-11"
      >
        <StepMark plus />
      </RoundButton>
    </div>
  );
}

function StepMark({ plus = false }: { plus?: boolean }) {
  return (
    <svg
      viewBox="0 0 20 20"
      className="size-5"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
      aria-hidden="true"
    >
      <path d="M5 10h10" />
      {plus ? <path d="M10 5v10" /> : null}
    </svg>
  );
}

/* -------------------------------------------------------------------------
 * States. One source for the whole app.
 * ---------------------------------------------------------------------- */

export { Note } from "@/components/ui/states";

/** A read that failed, with the one useful way out. */
export function ErrorNote({
  title,
  detail,
  actionLabel,
  onAction,
}: {
  title: string;
  detail: string;
  actionLabel?: string;
  onAction?: () => void;
}) {
  return (
    <Failure
      title={title}
      detail={detail}
      action={actionLabel}
      onAction={onAction}
    />
  );
}

/** A read in progress, with the reason. */
export function Loading({ label }: { label: string }) {
  return <Waiting>{label}</Waiting>;
}
