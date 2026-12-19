"use client";

import type { KeyboardEvent, ReactNode } from "react";
import { useTranslation } from "react-i18next";

import {
  type Flow,
  openCreated,
  type StepId,
  useStepNav,
} from "@/components/create/flow";
import { fitBox, modelName } from "@/components/create/geometry";
import { type Phase, useCreateState } from "@/components/create/store";
import { Forward } from "@/components/icons";
import { Pill } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import { androidName } from "@/lib/android";
import { cn } from "@/lib/utils";

const TOTAL = 4;

/**
 * Where the flow is, in the header: one segment per step, the current one
 * long. Read as "step 2 of 4"; it does not navigate, Back does.
 */
export function StepMeter({ step }: { step: number }) {
  const { t } = useTranslation();
  return (
    <div
      role="progressbar"
      aria-valuemin={1}
      aria-valuemax={TOTAL}
      aria-valuenow={step}
      aria-label={t("create.progress", { step, total: TOTAL })}
      className="flex items-center gap-2 pr-2"
    >
      <span className="flex items-center gap-1" aria-hidden="true">
        {Array.from({ length: TOTAL }, (_, index) => {
          const at = index + 1;
          return (
            <span
              key={index}
              className={cn(
                "block h-[3px] rounded-full",
                at === step
                  ? "create-meter-now bg-ink w-5"
                  : at < step
                    ? "bg-ink w-2"
                    : "bg-track w-2",
              )}
            />
          );
        })}
      </span>
    </div>
  );
}

/** The real aspect ratio of a screen as a line drawing, fitted into `max`. */
export function ShapeGlyph({
  width,
  height,
  max = 22,
  fold = false,
}: {
  width: number;
  height: number;
  max?: number;
  fold?: boolean;
}) {
  const box = fitBox(width, height, max - 2);
  const x = (max - box.width) / 2;
  const y = (max - box.height) / 2;
  const r = Math.max(1.5, Math.min(box.width, box.height) * 0.16);
  return (
    <svg
      width={max}
      height={max}
      viewBox={`0 0 ${max} ${max}`}
      aria-hidden="true"
      className="shrink-0"
    >
      <rect
        x={x + 0.75}
        y={y + 0.75}
        width={box.width - 1.5}
        height={box.height - 1.5}
        rx={r}
        fill="none"
        stroke="currentColor"
        strokeWidth="1.5"
      />
      {fold ? (
        <path
          d={`M${max / 2} ${y + 2.5}V${y + box.height - 2.5}`}
          stroke="currentColor"
          strokeWidth="1"
          strokeDasharray="1.5 1.5"
        />
      ) : null}
    </svg>
  );
}

/** A filled disc with a check when chosen, an empty ring when not. */
export function ChoiceMark({ checked }: { checked: boolean }) {
  return (
    <svg
      viewBox="0 0 20 20"
      className="size-5 shrink-0"
      aria-hidden="true"
      fill="none"
    >
      {checked ? (
        <>
          <circle cx="10" cy="10" r="9" fill="var(--ink)" />
          <path
            d="m6 10.2 2.6 2.6L14 7.4"
            stroke="var(--ground)"
            strokeWidth="1.8"
            strokeLinecap="round"
            strokeLinejoin="round"
            className="draw-line"
            style={{ "--len": 14 } as React.CSSProperties}
          />
        </>
      ) : (
        <circle
          cx="10"
          cy="10"
          r="8.5"
          stroke="var(--track)"
          strokeWidth="1.5"
        />
      )}
    </svg>
  );
}

/** One choice in a radio group, in the grouped-list row shape. */
export function ChoiceRow({
  checked,
  onSelect,
  icon,
  label,
  description,
  detail,
  disabled,
  focusable,
  dataKey,
  trailing,
}: {
  checked: boolean;
  onSelect: () => void;
  icon?: ReactNode;
  label: ReactNode;
  description?: ReactNode;
  detail?: ReactNode;
  disabled?: boolean;
  /** Roving tab stop: only one row of a group is in the tab order. */
  focusable?: boolean;
  dataKey?: string;
  trailing?: ReactNode;
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={checked}
      aria-disabled={disabled || undefined}
      tabIndex={focusable === undefined ? undefined : focusable ? 0 : -1}
      data-pressable={disabled ? undefined : ""}
      data-choice={dataKey}
      onClick={() => {
        if (!disabled) onSelect();
      }}
      className={cn(
        "group-row flex min-h-12 w-full items-center gap-3 px-4 py-2.5 text-left outline-none",
        "focus-visible:shadow-[inset_0_0_0_2px_var(--ring)]",
        disabled ? "cursor-not-allowed" : "cursor-pointer",
      )}
    >
      {icon ? (
        <span
          className={cn(
            "grid size-7 shrink-0 place-items-center",
            checked ? "text-ink" : "text-muted",
          )}
        >
          {icon}
        </span>
      ) : null}
      <span className="min-w-0 flex-1">
        <span
          className={cn(
            "block truncate text-base leading-5",
            disabled ? "text-muted" : "text-ink",
          )}
        >
          {label}
        </span>
        {description ? (
          <span className="text-muted mt-0.5 block text-xs leading-4">
            {description}
          </span>
        ) : null}
      </span>
      {detail ? (
        <span className="font-data text-muted max-w-[42%] shrink-0 truncate text-right text-xs">
          {detail}
        </span>
      ) : null}
      {trailing}
      {disabled ? null : <ChoiceMark checked={checked} />}
    </button>
  );
}

/** Arrow keys move the choice inside a radio group, as a native one does. */
export function radioKeys<T>(
  event: KeyboardEvent<HTMLElement>,
  rows: readonly T[],
  index: number,
  choose: (row: T) => void,
  keyOf: (row: T) => string,
) {
  const step: Record<string, number | "first" | "last"> = {
    ArrowDown: 1,
    ArrowRight: 1,
    ArrowUp: -1,
    ArrowLeft: -1,
    Home: "first",
    End: "last",
  };
  const move = step[event.key];
  if (move === undefined || rows.length === 0) return;
  event.preventDefault();
  const next =
    move === "first"
      ? 0
      : move === "last"
        ? rows.length - 1
        : Math.min(rows.length - 1, Math.max(0, Math.max(index, 0) + move));
  const row = rows[next];
  choose(row);
  const group = event.currentTarget;
  requestAnimationFrame(() => {
    group
      .querySelector<HTMLElement>(`[data-choice="${CSS.escape(keyOf(row))}"]`)
      ?.focus();
  });
}

/* -------------------------------------------------------------------------
 * The dock: the two actions every step shares
 * ---------------------------------------------------------------------- */

const PHASE_KEY: Record<Phase, string> = {
  create: "create.run.phase.create",
  hardware: "create.run.phase.hardware",
  storage: "create.run.phase.storage",
  start: "create.run.phase.start",
  open: "create.run.phase.open",
};

/**
 * Pinned above the tab bar on every step: what Create will make, or why it
 * cannot yet, then Next and Create. One tap on Create from any step makes the
 * device with every default filled in.
 */
export function Dock({
  flow,
  step,
  next,
}: {
  flow: Flow;
  step: StepId;
  next?: { step: StepId; label: string };
}) {
  const { t } = useTranslation();
  const { creation } = useCreateState();
  const { openDevice } = useShell();
  const go = useStepNav();

  let note: ReactNode;
  if (creation.running) {
    note = <RunLadder phases={creation.phases} at={creation.at} />;
  } else if (creation.failure) {
    note = (
      <div className="create-fail flex items-start gap-3" role="alert">
        <span className="min-w-0 flex-1">
          <span className="text-ink block text-sm">
            {creation.createdId
              ? t("create.run.partialTitle", { name: creation.name })
              : t("create.run.failedTitle", { name: creation.name })}
          </span>
          <span className="text-muted mt-0.5 block text-xs leading-4 break-words">
            {creation.failure}
          </span>
        </span>
        {creation.createdId ? (
          <Pill size="sm" onClick={() => openCreated(openDevice)}>
            {t("create.run.openCreated")}
          </Pill>
        ) : null}
      </div>
    );
  } else if (flow.blocker) {
    const fix =
      flow.blockerStep && flow.blockerStep !== step ? flow.blockerStep : null;
    note = (
      <p className="text-muted flex items-center gap-2 text-xs">
        <span className="min-w-0 flex-1 text-pretty">{flow.blocker}</span>
        {fix ? (
          <button
            type="button"
            onClick={() => go(fix)}
            className="text-ink shrink-0 rounded-full px-2 py-1 text-xs font-medium underline-offset-2 hover:underline"
          >
            {t(`create.block.fix.${fix}`)}
          </button>
        ) : null}
      </p>
    );
  } else {
    note = (
      <p className="text-muted truncate text-xs">
        {t("create.dockSummary", {
          model: flow.preset ? modelName(flow.preset) : "",
          version: flow.image?.image.api_major
            ? androidName(flow.image.image.api_major)
            : "",
        })}
      </p>
    );
  }

  return (
    <div
      className="create-dock sticky z-10 mt-2 px-4 pt-3 pb-3"
      // Sticky insets count from the scroll body's content box, and Screen
      // pads that box by the tab bar plus 1.5rem: -1.5rem lands on the bar.
      style={{ bottom: "-1.5rem" }}
    >
      <div className="min-h-5">{note}</div>
      <div className="mt-2.5 flex gap-2">
        {next ? (
          <Pill
            tone="soft"
            size="lg"
            className="flex-1"
            disabled={creation.running}
            aria-label={t("create.nextTo", { step: next.label })}
            onClick={() => go(next.step)}
          >
            {t("create.next")}
            <Forward className="-mr-1 size-4" />
          </Pill>
        ) : null}
        <Pill
          tone="solid"
          size="lg"
          className="flex-1"
          disabled={flow.blocker !== null || creation.running}
          aria-busy={creation.running || undefined}
          onClick={flow.submit}
        >
          {creation.running ? t("create.submitting") : t("create.submit")}
        </Pill>
      </div>
      <p role="status" aria-live="polite" className="sr-only">
        {creation.announcement}
      </p>
    </div>
  );
}

/**
 * The steps of one create, as rungs: filled when finished, the current one
 * sweeping. Only the steps this create really runs are drawn.
 */
function RunLadder({ phases, at }: { phases: Phase[]; at: number }) {
  const { t } = useTranslation();
  const current = phases[Math.min(at, phases.length - 1)];
  return (
    <div className="flex items-center gap-3">
      <span className="flex flex-1 gap-1" aria-hidden="true">
        {phases.map((phase, index) => (
          <span
            key={phase}
            className="bg-track relative block h-[3px] flex-1 overflow-hidden rounded-full"
          >
            {index < at ? (
              <span className="create-rung-fill bg-ink absolute inset-0 block" />
            ) : index === at ? (
              <span className="sweep bg-ink absolute inset-y-0 left-0 block" />
            ) : null}
          </span>
        ))}
      </span>
      <span key={current} className="tick-in text-ink shrink-0 text-xs">
        {current ? t(PHASE_KEY[current]) : null}
      </span>
    </div>
  );
}
