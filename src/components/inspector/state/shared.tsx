"use client";

/**
 * What the five state sections share beyond the section kit: the four states a
 * console-backed section can be in, the live region that says a value moved,
 * and the line a refused write leaves behind.
 *
 * Layout, rows, fields and choices come from `@/components/inspector/kit`, so
 * these sections read as the same instrument as every other device section.
 */

import { Body } from "@/components/inspector/kit";
import { Pill } from "@/components/phone/screen";
import { Empty, Note, Waiting } from "@/components/ui/states";

/**
 * The four states, in one place.
 *
 * `idle` is not the same as `empty`: idle means the device is down and
 * nothing was attempted, which is a different sentence from "this device
 * reported nothing". Both are different again from a read that failed, and
 * that one names what broke and offers the retry.
 *
 * Every state renders inside the kit `Body`, so `children` are the section's
 * blocks themselves, not another body.
 */
export function SectionState({
  phase,
  error,
  hasValue,
  emptyMessage,
  idleMessage,
  loadingMessage,
  retryLabel,
  onRetry,
  children,
}: {
  phase: "idle" | "loading" | "ready" | "error";
  error: string | null;
  hasValue: boolean;
  emptyMessage: string;
  idleMessage: string;
  loadingMessage: string;
  retryLabel: string;
  onRetry: () => void;
  children: React.ReactNode;
}) {
  if (phase === "idle" && !hasValue) {
    return (
      <Body>
        <Empty>{idleMessage}</Empty>
      </Body>
    );
  }
  if (phase === "loading" && !hasValue) {
    return (
      <Body>
        <Waiting>{loadingMessage}</Waiting>
      </Body>
    );
  }
  if (phase === "error" && !hasValue) {
    return (
      <Body>
        <p
          role="alert"
          className="text-sm text-pretty"
          style={{ color: "var(--error-ink)" }}
        >
          {error}
        </p>
        <Pill size="md" className="h-11 self-start" onClick={onRetry}>
          {retryLabel}
        </Pill>
      </Body>
    );
  }
  if (!hasValue) {
    return (
      <Body>
        <Empty>{emptyMessage}</Empty>
      </Body>
    );
  }
  // The ready body is the section's own blocks, in the one stack every
  // section uses; a refresh that failed after a good read sits at the foot.
  // A device that went down keeps its last reading with its controls locked,
  // and the reason sits on top (I10).
  return (
    <Body>
      {phase === "idle" ? <Note>{idleMessage}</Note> : null}
      {children}
      {phase === "error" && error ? <Note tone="error">{error}</Note> : null}
    </Body>
  );
}

/**
 * A polite live region.
 *
 * Device state moves under the user's hands — a route tick, a barrier, a
 * charger going in — and none of it was announced before. Mount one of these
 * per section and feed it the sentence.
 */
export function Live({ message }: { message: string | null }) {
  return (
    <span role="status" aria-live="polite" className="sr-only">
      {message ?? ""}
    </span>
  );
}

/** A write failure, shown where the write happened. Readable at every frame. */
export function WriteError({ error }: { error: string | null }) {
  if (!error) return null;
  return (
    <p
      role="alert"
      className="sec-arrive text-xs text-pretty"
      style={{ color: "var(--error-ink)" }}
    >
      {error}
    </p>
  );
}

export { Note, Waiting as Working } from "@/components/ui/states";
