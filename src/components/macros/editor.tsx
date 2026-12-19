"use client";

import type { TFunction } from "i18next";
import { useEffect, useId, useState } from "react";
import { useTranslation } from "react-i18next";

import { Chevron, Close, Plus } from "@/components/icons";
import { Field, RowPicker } from "@/components/inspector/kit";
import { exportToFile } from "@/components/macros/actions";
import {
  ADDABLE,
  blankStep,
  formatMs,
  loopMs,
  moveStep,
  readFraction,
  readMs,
  shortcutOf,
} from "@/components/macros/model";
import { deleteMacro, saveMacro } from "@/components/macros/store";
import { Pill } from "@/components/phone/screen";
import { askConfirm } from "@/components/shell/confirm";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { QuietAction } from "@/components/ui/states";
import { cn } from "@/lib/utils";
import type { Macro, MacroKind, MacroStep } from "@/types/macros";

/** The longest a recorded step list draws at once; more come on request. */
const PAGE = 200;

/**
 * The macro editor: a name, a shortcut, and the steps as one list. Each row
 * is the step's kind, its values in place, its delay, and controls to move or
 * remove it. Changes stay in the sheet until Save.
 */
export function MacroEditor({
  macro,
  onClose,
}: {
  /** The macro to edit, a new one (`id` empty), or `null` when closed. */
  macro: Macro | null;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const ids = useId();
  const [name, setName] = useState("");
  const [shortcut, setShortcut] = useState<string | null>(null);
  const [steps, setSteps] = useState<MacroStep[]>([]);
  const [adding, setAdding] = useState<MacroKind>("tap");
  const [shown, setShown] = useState(PAGE);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!macro) return;
    setName(macro.name);
    setShortcut(macro.shortcut);
    setSteps(macro.steps);
    setShown(PAGE);
  }, [macro]);

  const isNew = macro !== null && macro.id === "";
  const change = (index: number, step: MacroStep) =>
    setSteps((list) => list.map((item, at) => (at === index ? step : item)));

  return (
    <Dialog open={macro !== null} onOpenChange={(next) => !next && onClose()}>
      <DialogContent className="sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>
            {isNew ? t("macros.editor.newTitle") : t("macros.editor.title")}
          </DialogTitle>
          <DialogDescription>
            {t("macros.editor.summary", {
              count: steps.length,
              time: formatMs(loopMs(steps)),
            })}
          </DialogDescription>
        </DialogHeader>

        <div className="flex min-h-0 flex-col gap-4">
          <div className="grid gap-3 sm:grid-cols-[1fr_12rem]">
            <Field label={t("macros.editor.name")} htmlFor={`${ids}-name`}>
              <Input
                id={`${ids}-name`}
                value={name}
                maxLength={100}
                onChange={(event) => setName(event.target.value)}
              />
            </Field>
            <Field
              label={t("macros.editor.shortcut")}
              htmlFor={`${ids}-key`}
              hint={t("macros.editor.shortcutHint")}
            >
              <div className="flex items-center gap-1">
                <Input
                  id={`${ids}-key`}
                  className="font-data text-sm"
                  readOnly
                  value={shortcut ?? ""}
                  placeholder={t("macros.editor.shortcutNone")}
                  onKeyDown={(event) => {
                    if (event.key === "Tab") return;
                    event.preventDefault();
                    if (event.key === "Backspace" || event.key === "Delete") {
                      setShortcut(null);
                      return;
                    }
                    const next = shortcutOf(event);
                    if (next) setShortcut(next);
                  }}
                />
              </div>
            </Field>
          </div>

          <ol
            aria-label={t("macros.editor.steps")}
            className="-mx-1 flex max-h-[min(52vh,32rem)] flex-col overflow-y-auto"
          >
            {steps.slice(0, shown).map((step, index) => (
              <StepRow
                key={index}
                index={index}
                step={step}
                last={index === steps.length - 1}
                onChange={(next) => change(index, next)}
                onMove={(to) => setSteps((list) => moveStep(list, index, to))}
                onRemove={() =>
                  setSteps((list) => list.filter((_, at) => at !== index))
                }
                t={t}
              />
            ))}
            {steps.length === 0 ? (
              <li className="text-muted px-2 py-4 text-sm">
                {t("macros.editor.empty")}
              </li>
            ) : null}
            {steps.length > shown ? (
              <li className="px-1 py-2">
                <QuietAction onClick={() => setShown((n) => n + PAGE)}>
                  {t("macros.editor.more", { count: steps.length - shown })}
                </QuietAction>
              </li>
            ) : null}
          </ol>

          <div className="flex items-center gap-2">
            <RowPicker
              label={t("macros.editor.kind")}
              value={adding}
              options={ADDABLE.map((kind) => ({
                value: kind,
                label: t(`macros.kinds.${kind}`),
              }))}
              onChange={setAdding}
            />
            <Pill
              tone="soft"
              onClick={() => {
                setSteps((list) => [...list, blankStep(adding)]);
                setShown((n) => Math.max(n, steps.length + 1));
              }}
            >
              <Plus className="size-4" />
              {t("macros.editor.add")}
            </Pill>
          </div>
        </div>

        <DialogFooter className="flex-wrap">
          {!isNew && macro ? (
            <>
              <QuietAction
                tone="danger"
                disabled={busy}
                onClick={async () => {
                  const sure = await askConfirm({
                    title: t("macros.editor.deleteTitle", { name: macro.name }),
                    body: t("macros.editor.deleteBody"),
                    action: t("macros.editor.delete"),
                    destructive: true,
                  });
                  if (!sure) return;
                  if (await deleteMacro(macro.id, t("macros.errors.delete")))
                    onClose();
                }}
              >
                {t("macros.editor.delete")}
              </QuietAction>
              <QuietAction onClick={() => void exportToFile(macro, t)}>
                {t("macros.export")}
              </QuietAction>
            </>
          ) : null}
          <Pill
            tone="solid"
            className="ml-auto"
            disabled={busy || name.trim() === ""}
            onClick={async () => {
              if (!macro) return;
              setBusy(true);
              const saved = await saveMacro(
                {
                  id: isNew ? undefined : macro.id,
                  name: name.trim(),
                  steps,
                  shortcut,
                },
                t("macros.errors.save"),
              );
              setBusy(false);
              if (saved) onClose();
            }}
          >
            {t("macros.editor.save")}
          </Pill>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function StepRow({
  index,
  step,
  last,
  onChange,
  onMove,
  onRemove,
  t,
}: {
  index: number;
  step: MacroStep;
  last: boolean;
  onChange: (step: MacroStep) => void;
  onMove: (to: number) => void;
  onRemove: () => void;
  t: TFunction;
}) {
  const at = t("macros.editor.stepLabel", { n: index + 1 });
  return (
    <li className="group-row flex flex-col gap-1 px-1 py-1.5" aria-label={at}>
      <span className="flex items-center gap-2">
        <span className="font-data text-faint w-7 shrink-0 text-right text-xs">
          {index + 1}
        </span>
        <span className="text-ink min-w-0 flex-1 truncate text-sm">
          {t(`macros.kinds.${step.kind}`)}
        </span>
        <Num
          label={t("macros.editor.delay", { n: index + 1 })}
          unit="ms"
          value={step.delayMs}
          read={(text) => readMs(text)}
          onCommit={(delayMs) => onChange({ ...step, delayMs })}
        />
        <Mini
          label={t("macros.editor.up", { n: index + 1 })}
          disabled={index === 0}
          onClick={() => onMove(index - 1)}
        >
          <Chevron className="size-4 rotate-180" />
        </Mini>
        <Mini
          label={t("macros.editor.down", { n: index + 1 })}
          disabled={last}
          onClick={() => onMove(index + 1)}
        >
          <Chevron className="size-4" />
        </Mini>
        <Mini
          label={t("macros.editor.remove", { n: index + 1 })}
          onClick={onRemove}
        >
          <Close className="size-4" />
        </Mini>
      </span>
      {step.kind === "screenshot" ? null : (
        <span className="flex min-w-0 flex-wrap items-center gap-1.5 pl-9">
          <Values step={step} onChange={onChange} t={t} />
        </span>
      )}
    </li>
  );
}

/** The values of a step, in place. */
function Values({
  step,
  onChange,
  t,
}: {
  step: MacroStep;
  onChange: (step: MacroStep) => void;
  t: TFunction;
}) {
  const point = (keyX: "x" | "toX", keyY: "y" | "toY") => {
    const s = step as MacroStep & Record<string, number>;
    return (
      <>
        <Num
          label={t(`macros.editor.${keyX}`)}
          value={s[keyX]}
          read={readFraction}
          onCommit={(value) =>
            onChange({ ...step, [keyX]: value } as MacroStep)
          }
        />
        <Num
          label={t(`macros.editor.${keyY}`)}
          value={s[keyY]}
          read={readFraction}
          onCommit={(value) =>
            onChange({ ...step, [keyY]: value } as MacroStep)
          }
        />
      </>
    );
  };
  switch (step.kind) {
    case "tap":
      return point("x", "y");
    case "longPress":
      return (
        <>
          {point("x", "y")}
          <Num
            label={t("macros.editor.hold")}
            unit="ms"
            value={step.holdMs}
            read={(text) => {
              const ms = readMs(text, 10_000);
              return ms ? ms : null;
            }}
            onCommit={(holdMs) => onChange({ ...step, holdMs })}
          />
        </>
      );
    case "swipe":
    case "scroll":
      return (
        <>
          {point("x", "y")}
          <span aria-hidden="true" className="text-faint text-xs">
            →
          </span>
          {point("toX", "toY")}
          {step.kind === "swipe" ? (
            <Num
              label={t("macros.editor.duration")}
              unit="ms"
              value={step.durationMs}
              read={(text) => readMs(text, 30_000)}
              onCommit={(durationMs) => onChange({ ...step, durationMs })}
            />
          ) : null}
        </>
      );
    case "touch":
      return (
        <>
          <span className="text-muted text-xs">
            {t(`macros.phases.${step.phase}`)}
          </span>
          {point("x", "y")}
          {step.finger > 0 ? (
            <span className="font-data text-muted text-xs">
              {t("macros.editor.finger", { n: step.finger + 1 })}
            </span>
          ) : null}
        </>
      );
    case "key":
      return (
        <Text
          label={t("macros.editor.key")}
          value={step.key}
          data
          onCommit={(key) => onChange({ ...step, key: key.trim() || step.key })}
        />
      );
    case "text":
      return (
        <Text
          label={t("macros.editor.text")}
          value={step.text}
          onCommit={(text) => onChange({ ...step, text })}
        />
      );
    case "wait":
      return (
        <Num
          label={t("macros.editor.wait")}
          unit="ms"
          value={step.ms}
          read={(text) => readMs(text)}
          onCommit={(ms) => onChange({ ...step, ms })}
        />
      );
    case "launchApp":
      return (
        <Text
          label={t("macros.editor.package")}
          value={step.package}
          data
          placeholder="com.example.app"
          onCommit={(value) => onChange({ ...step, package: value.trim() })}
        />
      );
    case "shell":
      return (
        <Text
          label={t("macros.editor.command")}
          value={step.command}
          data
          placeholder="input keyevent HOME"
          onCommit={(command) => onChange({ ...step, command })}
        />
      );
    case "screenshot":
      return null;
  }
}

/** A number in place: kept as text while typed, read on blur or Enter. */
function Num({
  label,
  value,
  unit,
  read,
  onCommit,
}: {
  label: string;
  value: number;
  unit?: string;
  read: (text: string) => number | null;
  onCommit: (value: number) => void;
}) {
  const [text, setText] = useState(String(value));
  useEffect(() => setText(String(value)), [value]);
  const commit = () => {
    const next = read(text);
    if (next === null) setText(String(value));
    else if (next !== value) onCommit(next);
    else setText(String(value));
  };
  return (
    <span className="flex shrink-0 items-center gap-0.5">
      <Input
        aria-label={label}
        title={label}
        inputMode="decimal"
        value={text}
        onChange={(event) => setText(event.target.value)}
        onBlur={commit}
        onKeyDown={(event) => {
          if (event.key === "Enter") event.currentTarget.blur();
        }}
        className={cn(
          "font-data h-9 shrink-0 px-2 text-sm",
          unit ? "w-[4.5rem]" : "w-16",
        )}
      />
      {unit ? <span className="text-faint text-xs">{unit}</span> : null}
    </span>
  );
}

function Text({
  label,
  value,
  data = false,
  placeholder,
  onCommit,
}: {
  label: string;
  value: string;
  data?: boolean;
  placeholder?: string;
  onCommit: (value: string) => void;
}) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  return (
    <Input
      aria-label={label}
      title={label}
      value={text}
      placeholder={placeholder}
      onChange={(event) => setText(event.target.value)}
      onBlur={() => {
        if (text !== value) onCommit(text);
      }}
      onKeyDown={(event) => {
        if (event.key === "Enter") event.currentTarget.blur();
      }}
      className={cn(
        "h-9 w-auto min-w-[8rem] flex-1 px-2 text-sm",
        data && "font-data",
      )}
    />
  );
}

function Mini({
  label,
  disabled,
  onClick,
  children,
}: {
  label: string;
  disabled?: boolean;
  onClick: () => void;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      disabled={disabled}
      onClick={onClick}
      className="pill text-muted hover:bg-raised hover:text-ink grid size-8 shrink-0 place-items-center rounded-full disabled:opacity-(--disabled)"
    >
      {children}
    </button>
  );
}
