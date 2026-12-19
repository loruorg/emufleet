"use client";

/**
 * The parts every settings surface is built from, in the phone grammar.
 *
 * Three rules hold this area together, and they are all enforced here rather
 * than remembered at each call site:
 *
 * 1. **Rows live in grouped lists.** A settings screen is `Group`s of rows
 *    (from `phone/screen`); {@link SettingRow} is the row for a control and
 *    {@link FactRow} the row for a measured value.
 * 2. **Every surface has four states.** {@link Waiting}, {@link Failed},
 *    {@link Empty} and the loaded one. `Failed` will not compile without a
 *    reason and a way out, because the failure this replaces was a swallowed
 *    `console.error` that rendered as an empty list.
 * 3. **Nothing is hidden behind an animation.** No height or opacity is ever
 *    animated to hide content; a closed disclosure genuinely does not render
 *    its body, and an open one is on screen from its first frame.
 */

import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { motion } from "motion/react";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, Chevron, Copy, Folder } from "@/components/icons";
import { Button } from "@/components/ui/button";
import { messageOf } from "@/hooks/use-fleet";
import { useReveal, useTransitionFor } from "@/lib/motion";
import { showErrorToast } from "@/lib/toast-utils";
import { cn } from "@/lib/utils";

/**
 * A value is data, set in the data face, when it carries a figure or a path:
 * a size, a port, a version, a folder. Plain words stay in the UI face.
 */
function dataFace(value: React.ReactNode): boolean {
  if (typeof value === "number") return true;
  if (typeof value !== "string") return true;
  return /[\d/\\]/.test(value);
}

/* -------------------------------------------------------------------------
 * Rows
 * ---------------------------------------------------------------------- */

/**
 * One control inside a group: its name (and the current value, when the
 * control does not show it) on the first line, the control under it, the
 * consequence under that. Full width, because a 400px column has no room for
 * a label column beside a control.
 */
export function SettingRow({
  label,
  value,
  note,
  children,
  className,
}: {
  label: React.ReactNode;
  value?: React.ReactNode;
  note?: React.ReactNode;
  children?: React.ReactNode;
  className?: string;
}) {
  return (
    <div
      className={cn("group-row flex flex-col gap-2.5 px-4 py-3.5", className)}
    >
      <div className="flex min-h-5 items-baseline justify-between gap-3">
        <span className="text-ink text-base leading-5">{label}</span>
        {value !== undefined && value !== null ? (
          <span
            className={cn(
              "text-muted min-w-0 truncate",
              dataFace(value) ? "font-data text-xs" : "text-sm",
            )}
          >
            {value}
          </span>
        ) : null}
      </div>
      {children}
      {note}
    </div>
  );
}

/**
 * A measured fact inside a group. Inline: the label left, the value right in
 * the data face. Stacked: the value under the label and allowed to wrap,
 * for paths and long hardware strings that must be read whole.
 */
export function FactRow({
  label,
  value,
  title,
  tone,
  stacked = false,
  icon,
  children,
}: {
  label: React.ReactNode;
  value: React.ReactNode;
  title?: string;
  tone?: string;
  stacked?: boolean;
  icon?: React.ReactNode;
  /** Trailing controls, such as a copy button. */
  children?: React.ReactNode;
}) {
  const hover = title ?? (typeof value === "string" ? value : undefined);
  return (
    <div className="group-row flex min-h-12 items-center gap-3 px-4 py-2.5">
      {icon ? (
        <span className="text-ink grid size-7 shrink-0 place-items-center">
          {icon}
        </span>
      ) : null}
      {stacked ? (
        <span className="flex min-w-0 flex-1 flex-col gap-1">
          <span className="text-ink text-base leading-5">{label}</span>
          <span
            className={cn(
              "leading-4 break-words",
              dataFace(value) ? "font-data text-xs" : "text-sm",
            )}
            style={{ color: tone ?? "var(--muted)" }}
            title={hover}
          >
            {value}
          </span>
        </span>
      ) : (
        <>
          <span className="text-ink min-w-0 flex-1 text-base leading-5">
            {label}
          </span>
          <span
            className={cn(
              "max-w-[58%] shrink-0 truncate text-right",
              dataFace(value) ? "font-data text-xs" : "text-sm",
            )}
            style={{ color: tone ?? "var(--muted)" }}
            title={hover}
          >
            {value}
          </span>
        </>
      )}
      {children}
    </div>
  );
}

/**
 * A filesystem path that wraps after its separators rather than mid-name,
 * so a long path in a narrow column still reads folder by folder.
 */
export function PathText({ path }: { path: string }) {
  const parts = path.split(/(?<=[\\/])/);
  return (
    <>
      {parts.map((part, index) => (
        // The path is static, so the position IS the identity.
        <span key={index}>
          {part}
          <wbr />
        </span>
      ))}
    </>
  );
}

/**
 * One control in a section column: its name and its CURRENT value on one
 * line, the control under it, the consequence under that.
 *
 * The value shown is always the one the device reported back, never the one
 * that was typed: three of the tools behind these settings report success
 * while doing nothing, so the read-back is the only honest source.
 */
export function Field({
  label,
  value,
  valueTone,
  valueTitle,
  note,
  children,
}: {
  label: string;
  value?: React.ReactNode;
  valueTone?: string;
  valueTitle?: string;
  note?: React.ReactNode;
  children?: React.ReactNode;
}) {
  return (
    <div className="flex flex-col gap-2 py-3.5 first:pt-1 last:pb-1">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-ink shrink-0 text-base">{label}</span>
        {value !== undefined && value !== null ? (
          <span
            className="font-data min-w-0 truncate text-xs"
            style={{ color: valueTone ?? "var(--ink)" }}
            title={
              valueTitle ?? (typeof value === "string" ? value : undefined)
            }
          >
            {value}
          </span>
        ) : null}
      </div>
      {children}
      {note}
    </div>
  );
}

/* -------------------------------------------------------------------------
 * Controls
 * ---------------------------------------------------------------------- */

export interface SegmentedOption<T extends string> {
  value: T;
  label: string;
  /** A bare mark. Never given a tile, a chip or a circle. */
  mark?: React.ReactNode;
}

/**
 * A real radiogroup, drawn as the phone's segmented control: a round track
 * and a knob that slides to the choice.
 *
 * It implements the contract: ONE tab stop, arrows move and select with
 * wrapping, Home and End jump to the ends, and focus follows the selection.
 * `onChange` also gets the segment that was chosen, so a caller can start an
 * effect from where the finger was.
 *
 * Full width by default, segments sharing it equally; `fit` sizes the track
 * to its labels instead.
 */
export function Segmented<T extends string>({
  label,
  value,
  options,
  onChange,
  layoutId,
  fit = false,
}: {
  label: string;
  value: T;
  options: readonly SegmentedOption<T>[];
  onChange: (value: T, segment: HTMLElement | null) => void;
  /** Unique per instance: two groups must never share one knob. */
  layoutId: string;
  fit?: boolean;
}) {
  const transition = useTransitionFor("layout");
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const index = Math.max(
    0,
    options.findIndex((option) => option.value === value),
  );

  const move = useCallback(
    (next: number) => {
      const bounded = (next + options.length) % options.length;
      const segment = refs.current[bounded] ?? null;
      onChange(options[bounded].value, segment);
      segment?.focus();
    },
    [options, onChange],
  );

  const onKeyDown = (event: React.KeyboardEvent) => {
    switch (event.key) {
      case "ArrowRight":
      case "ArrowDown":
        event.preventDefault();
        move(index + 1);
        break;
      case "ArrowLeft":
      case "ArrowUp":
        event.preventDefault();
        move(index - 1);
        break;
      case "Home":
        event.preventDefault();
        move(0);
        break;
      case "End":
        event.preventDefault();
        move(options.length - 1);
        break;
      default:
        break;
    }
  };

  return (
    <div
      role="radiogroup"
      aria-label={label}
      onKeyDown={onKeyDown}
      className={cn(
        "seg-track items-stretch gap-0.5 rounded-full p-[3px]",
        fit ? "inline-flex w-fit max-w-full" : "flex w-full",
      )}
    >
      {options.map((option, position) => {
        const selected = option.value === value;
        return (
          <button
            key={option.value}
            ref={(node) => {
              refs.current[position] = node;
            }}
            type="button"
            role="radio"
            aria-checked={selected}
            tabIndex={selected ? 0 : -1}
            title={option.label}
            onClick={(event) => onChange(option.value, event.currentTarget)}
            className={cn(
              "relative flex h-[34px] min-w-0 cursor-pointer items-center justify-center gap-1.5 rounded-full px-3 text-sm whitespace-nowrap outline-none",
              "transition-colors duration-150",
              fit ? "" : "flex-1",
              selected ? "text-ink font-medium" : "text-muted hover:text-ink",
            )}
          >
            {selected ? (
              <motion.span
                layoutId={layoutId}
                transition={transition}
                aria-hidden="true"
                className="seg-knob absolute inset-0 rounded-full"
              />
            ) : null}
            {option.mark ? (
              <span className="relative shrink-0">{option.mark}</span>
            ) : null}
            <span className="relative truncate">{option.label}</span>
          </button>
        );
      })}
    </div>
  );
}

/**
 * A field that commits on Enter or on its own action, and shows the value the
 * device reported BACK rather than the one that was typed.
 */
export function CommitField({
  label,
  value,
  placeholder,
  action,
  onCommit,
  busy,
  disabled,
  invalid,
  type = "text",
  width,
}: {
  label: string;
  value: string;
  placeholder?: string;
  action: string;
  onCommit: (value: string) => void;
  busy?: boolean;
  disabled?: boolean;
  invalid?: boolean;
  type?: "text" | "number";
  width?: number;
}) {
  const id = useId();
  const [draft, setDraft] = useState(value);
  const [touched, setTouched] = useState(false);
  const current = touched ? draft : value;

  return (
    <form
      className="flex w-full items-center gap-2"
      onSubmit={(event) => {
        event.preventDefault();
        if (!disabled && !busy) onCommit(current.trim());
      }}
    >
      <label className="sr-only" htmlFor={id}>
        {label}
      </label>
      <input
        id={id}
        type={type}
        value={current}
        placeholder={placeholder}
        disabled={disabled}
        aria-invalid={invalid || undefined}
        onChange={(event) => {
          setTouched(true);
          setDraft(event.target.value);
        }}
        onBlur={() => {
          if (draft === value) setTouched(false);
        }}
        style={width ? { width } : undefined}
        // The edge is tone, not a drawn box: the field sits a step below its
        // surface.
        className={cn(
          "bg-sunken text-ink placeholder:text-muted font-data h-11 min-w-0 rounded-md px-3.5 text-sm outline-none",
          "focus:shadow-[inset_0_0_0_1.5px_var(--muted)]",
          "aria-invalid:shadow-[inset_0_0_0_1.5px_var(--error-ink)]",
          "transition-[box-shadow] duration-150",
          "disabled:pointer-events-none disabled:opacity-(--disabled)",
          width ? "" : "flex-1",
        )}
      />
      <Button
        type="submit"
        variant="soft"
        className="h-11"
        // Not disabled by `invalid`: a disabled default button blocks Enter,
        // and the corrected value has to be able to commit.
        disabled={disabled || busy}
        aria-busy={busy || undefined}
      >
        {action}
      </Button>
    </form>
  );
}

/**
 * Copy a value to the clipboard. The mark turns into a check for a beat when
 * the copy landed, which is the whole confirmation.
 */
export function CopyButton({ value, label }: { value: string; label: string }) {
  const { t } = useTranslation();
  const [state, setState] = useState<"idle" | "done" | "failed">("idle");

  useEffect(() => {
    if (state === "idle") return;
    const timer = window.setTimeout(() => setState("idle"), 1400);
    return () => window.clearTimeout(timer);
  }, [state]);

  const name =
    state === "done"
      ? t("settings.storage.copied")
      : state === "failed"
        ? t("settings.storage.copyFailed")
        : label;

  return (
    <button
      type="button"
      onClick={() => {
        void navigator.clipboard
          ?.writeText(value)
          .then(() => setState("done"))
          .catch(() => setState("failed"));
      }}
      disabled={value.length === 0}
      aria-label={name}
      title={name}
      className="pill text-muted hover:bg-raised hover:text-ink grid size-9 shrink-0 cursor-pointer place-items-center rounded-full outline-none"
    >
      {state === "done" ? (
        <Check key="done" className="tick-in text-ink size-4" />
      ) : (
        <Copy key="idle" className="size-4" />
      )}
      <span className="sr-only" aria-live="polite">
        {state === "idle" ? "" : name}
      </span>
    </button>
  );
}

/** The file manager of this platform, by name. */
function fileManager(): "finder" | "explorer" | "other" {
  if (typeof navigator === "undefined") return "other";
  if (/Mac/.test(navigator.userAgent)) return "finder";
  if (/Windows/.test(navigator.userAgent)) return "explorer";
  return "other";
}

/** Show a folder in the platform's file manager. */
export function RevealButton({ path, name }: { path: string; name: string }) {
  const { t } = useTranslation();
  const label = t(`settings.storage.reveal.${fileManager()}`, { name });
  return (
    <button
      type="button"
      onClick={() =>
        void revealItemInDir(path).catch((failure) =>
          showErrorToast(
            t("settings.storage.revealFailed"),
            messageOf(failure),
          ),
        )
      }
      disabled={path.length === 0}
      aria-label={label}
      title={label}
      className="pill text-muted hover:bg-raised hover:text-ink grid size-9 shrink-0 cursor-pointer place-items-center rounded-full outline-none"
    >
      <Folder className="size-4" />
    </button>
  );
}

/**
 * Progressive disclosure.
 *
 * Closed, the body is genuinely not rendered; open, it is on screen at full
 * height from the first frame and only travels a few pixels. No height is
 * animated, so a dead animation engine can never leave a section collapsed
 * over its own content.
 */
export function Disclosure({
  label,
  hideLabel,
  children,
}: {
  label: string;
  hideLabel: string;
  children: React.ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const transition = useTransitionFor("state");
  const reveal = useReveal({ y: 4 });

  return (
    <div className="mt-1">
      <button
        type="button"
        onClick={() => setOpen(!open)}
        aria-expanded={open}
        className="pill text-muted hover:bg-raised hover:text-ink -ml-2.5 flex h-8 cursor-pointer items-center gap-1.5 rounded-full px-2.5 text-xs outline-none"
      >
        <motion.span
          aria-hidden="true"
          className="flex shrink-0"
          initial={false}
          animate={{ rotate: open ? 0 : -90 }}
          transition={transition}
        >
          <Chevron className="size-3.5" />
        </motion.span>
        {open ? hideLabel : label}
      </button>
      {open ? (
        <motion.div
          initial={reveal.initial}
          animate={reveal.animate}
          transition={transition}
          className="mt-1.5"
        >
          {children}
        </motion.div>
      ) : null}
    </div>
  );
}

/** One probe: the command that was run, and what the device answered. */
export function ProbeRow({
  command,
  answer,
  usable,
  usableLabel,
  unusableLabel,
}: {
  command: string;
  answer: string;
  usable: boolean;
  usableLabel: string;
  unusableLabel: string;
}) {
  return (
    <div className="flex flex-col gap-0.5 py-1.5">
      <div className="flex items-baseline justify-between gap-3">
        <code className="font-data text-ink min-w-0 flex-1 truncate text-xs">
          {command}
        </code>
        <span
          className="shrink-0 text-xs"
          style={{
            color: usable ? "var(--running-ink)" : "var(--muted)",
          }}
        >
          {usable ? usableLabel : unusableLabel}
        </span>
      </div>
      <p className="text-muted font-data text-micro break-words">{answer}</p>
    </div>
  );
}

/* -------------------------------------------------------------------------
 * States
 *
 * One source for the whole app. `Failed` keeps its local name because that is
 * what this area's call sites read as, but the treatment is the shared one.
 * ---------------------------------------------------------------------- */

export {
  Empty,
  Failure as Failed,
  Note,
  QuietAction,
  Waiting,
} from "@/components/ui/states";
