"use client";

/**
 * The small shared pieces the apps, files, log and shell surfaces are built
 * from, in the phone grammar of the device sections.
 *
 * Every read has four states: idle, loading, ready and error are distinct, and
 * `ready` with nothing in it is not the same as "we have not asked yet". A
 * verdict carries its meaning by SHAPE, a filled disc with a check or an open
 * ring with a stroke through it, so it reads without colour.
 */

import type * as React from "react";
import { useEffect, useId, useState } from "react";

import { Field, TextInput } from "@/components/inspector/kit";
import { Pill, Row, Switch } from "@/components/phone/screen";
import { Waiting } from "@/components/ui/states";

/* -------------------------------------------------------------------------
 * Entry
 * ---------------------------------------------------------------------- */

/** A host or guest path: a 44px well in the data face that accepts Enter. */
export function PathField({
  label,
  hint,
  value,
  placeholder,
  onChange,
  onSubmit,
  disabled,
}: {
  label: string;
  hint?: string;
  value: string;
  placeholder: string;
  onChange: (next: string) => void;
  onSubmit?: () => void;
  disabled?: boolean;
}) {
  const id = useId();
  return (
    <Field label={label} hint={hint} htmlFor={id}>
      <TextInput
        id={id}
        data
        value={value}
        spellCheck={false}
        autoComplete="off"
        autoCapitalize="off"
        disabled={disabled}
        placeholder={placeholder}
        title={value || placeholder}
        onChange={(event) => onChange(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter" && onSubmit) {
            event.preventDefault();
            onSubmit();
          }
        }}
      />
    </Field>
  );
}

/** One on/off option as a row: the label, its consequence, the switch. */
export function SwitchRow({
  label,
  hint,
  checked,
  onChange,
  disabled,
}: {
  label: string;
  hint?: string;
  checked: boolean;
  onChange: (next: boolean) => void;
  disabled?: boolean;
}) {
  return (
    <Row label={label} description={hint}>
      <Switch
        checked={checked}
        onChange={onChange}
        label={label}
        disabled={disabled}
      />
    </Row>
  );
}

/* -------------------------------------------------------------------------
 * Read states
 * ---------------------------------------------------------------------- */

/**
 * The one place loading, empty and error are rendered.
 *
 * An error always names what failed and offers the retry, because
 * `console.error` is stripped from the production build and a swallowed
 * failure renders as a false empty state.
 */
export function ReadState({
  state,
  error,
  empty,
  onRetry,
  retryLabel,
  loadingLabel,
  failedLabel,
}: {
  state: "idle" | "loading" | "ready" | "error";
  error?: string | null;
  empty?: string;
  onRetry?: () => void;
  retryLabel: string;
  loadingLabel: string;
  failedLabel: string;
}) {
  if (state === "loading") {
    return <Waiting>{loadingLabel}</Waiting>;
  }

  if (state === "error") {
    return (
      <div role="alert" className="flex flex-col items-start gap-2">
        <p className="text-sm" style={{ color: "var(--error-ink)" }}>
          {failedLabel}
        </p>
        {error ? (
          <p className="font-data text-muted text-xs break-all">{error}</p>
        ) : null}
        {onRetry ? (
          <Pill size="md" className="h-11" onClick={onRetry}>
            {retryLabel}
          </Pill>
        ) : null}
      </div>
    );
  }

  if (state === "ready" && empty) {
    return <p className="text-muted text-sm text-pretty">{empty}</p>;
  }

  // `idle` renders nothing: the surface has not asked yet, and saying "empty"
  // here is the exact lie this component exists to prevent.
  return null;
}

/* -------------------------------------------------------------------------
 * Outcomes
 * ---------------------------------------------------------------------- */

/** The verdict mark: a filled disc with a check, or an open ring struck through. */
export function VerdictMark({ ok, size = 18 }: { ok: boolean; size?: number }) {
  return (
    <svg
      viewBox="0 0 18 18"
      width={size}
      height={size}
      aria-hidden="true"
      className="text-ink shrink-0"
    >
      {ok ? (
        <>
          <circle cx="9" cy="9" r="8" fill="currentColor" />
          <path
            d="m5.4 9.2 2.4 2.4 4.8-5"
            fill="none"
            stroke="var(--panel)"
            strokeWidth="1.6"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </>
      ) : (
        <>
          <circle
            cx="9"
            cy="9"
            r="7.25"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.5"
          />
          <path
            d="M4.2 13.8 13.8 4.2"
            stroke="currentColor"
            strokeWidth="1.5"
            strokeLinecap="round"
          />
        </>
      )}
    </svg>
  );
}

/** What a command did, with what the tool printed one press away. */
export function Verdict({
  ok,
  title,
  body,
  raw,
  detailsLabel,
  hideLabel,
}: {
  ok: boolean;
  title: string;
  body?: string | null;
  raw?: string | null;
  detailsLabel: string;
  hideLabel: string;
}) {
  return (
    <div className="flex gap-3" role={ok ? undefined : "alert"}>
      <span className="mt-px">
        <VerdictMark ok={ok} />
      </span>
      <div className="min-w-0 flex-1">
        <p
          className="text-ink text-sm text-pretty break-words"
          style={{ fontWeight: ok ? 400 : 500 }}
        >
          {title}
        </p>
        {body ? (
          <p className="text-muted mt-0.5 text-xs text-pretty break-words">
            {body}
          </p>
        ) : null}
        {raw ? (
          <Disclosure showLabel={detailsLabel} hideLabel={hideLabel}>
            <pre className="apps-well font-data text-muted mt-1 max-h-48 overflow-auto p-3 text-xs whitespace-pre-wrap">
              {raw}
            </pre>
          </Disclosure>
        ) : null}
      </div>
    </div>
  );
}

/** A "show me what the tool printed" toggle. Content is never pre-hidden. */
export function Disclosure({
  showLabel,
  hideLabel,
  children,
}: {
  showLabel: string;
  hideLabel: string;
  children: React.ReactNode;
}) {
  const [open, setOpen] = useState(false);
  return (
    <div>
      <Pill
        tone="ghost"
        size="sm"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="text-muted hover:text-ink -ml-3.5 h-11"
      >
        {open ? hideLabel : showLabel}
      </Pill>
      {open ? children : null}
    </div>
  );
}

/* -------------------------------------------------------------------------
 * Live regions
 * ---------------------------------------------------------------------- */

/**
 * A polite live region.
 *
 * Device status moves stopped → booting → running, an install lands, a crash
 * arrives — and none of it reached assistive tech before. The text is rendered
 * for real (never `display:none`) inside a visually-hidden span, so a reader
 * announces it and a sighted user is not shown a duplicate.
 */
export function Announce({ message }: { message: string | null }) {
  const [held, setHeld] = useState("");

  useEffect(() => {
    if (!message) return;
    // Re-announce an identical message by clearing first; a live region that
    // receives the same string twice says nothing the second time.
    setHeld("");
    const id = window.setTimeout(() => setHeld(message), 60);
    return () => window.clearTimeout(id);
  }, [message]);

  return (
    <span aria-live="polite" aria-atomic="true" className="sr-only">
      {held}
    </span>
  );
}

/** `com.google.android.youtube` → `youtube`. The eye scans the leaf, not the org. */
export function shortName(name: string): string {
  const parts = name.split(".");
  const leaf = parts[parts.length - 1] ?? name;
  return leaf.length > 1 ? leaf : name;
}
