"use client";

import { type FormEvent, useId, useState } from "react";
import { useTranslation } from "react-i18next";

import { useLast } from "@/components/compat/use-last";
import { Pill, SelectMark } from "@/components/phone/screen";
import { useLabels } from "@/components/phones/value-labels";
import {
  choicesOf,
  isChanged,
  type Leaf,
  readValue,
  unitOf,
  type Value,
  writeValue,
} from "@/components/phones/values-model";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { changeAt, listAbove } from "@/hooks/phones-model";
import { asPhoneFailure, changePhone } from "@/hooks/use-phones";
import type { Phone } from "@/types/phones";

/** A text longer than this needs more than one line. */
const ONE_LINE = 34;

/** Change one value, or add one to a table of names. */
export function ValueSheet({
  phone,
  leaf,
  addTo,
  onClose,
}: {
  phone: Phone;
  leaf: Leaf | null;
  /** The table that gets a new name. */
  addTo: readonly string[] | null;
  onClose: () => void;
}) {
  const open = leaf !== null || addTo !== null;
  const shown = useLast(leaf);
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
      <DialogContent>
        {open && addTo ? (
          <AddForm phone={phone} path={addTo} onClose={onClose} />
        ) : open && shown ? (
          <ValueForm phone={phone} leaf={shown} onClose={onClose} />
        ) : null}
      </DialogContent>
    </Dialog>
  );
}

/** The sheet is there to type in. A stable function runs once for an element. */
const focusOnce = (element: HTMLTextAreaElement | null) => element?.focus();

/** Save and close, or stay open with the sentence of the backend. */
function useSave(phone: Phone, onClose: () => void) {
  const labels = useLabels();
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const save = async (path: readonly string[], value: Value | null) => {
    setBusy(true);
    try {
      await changePhone(phone.id, changeAt(phone.device, path, value));
      onClose();
    } catch (cause) {
      const { message, path: named } = asPhoneFailure(cause);
      // The backend names a value by its path, and the sheet by its words.
      setProblem(
        named
          ? message.replaceAll(named, labels.value(named.split(".")))
          : message,
      );
      setBusy(false);
    }
  };
  return { problem, setProblem, busy, save };
}

function ValueForm({
  phone,
  leaf,
  onClose,
}: {
  phone: Phone;
  leaf: Leaf;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const labels = useLabels();
  const id = useId();
  const [typed, setTyped] = useState(() => writeValue(leaf.value));
  const { problem, setProblem, busy, save } = useSave(phone, onClose);
  const label = labels.value(leaf.path);
  const unit = unitOf(leaf.path);
  const list = listAbove(phone.device, leaf.path);
  const isList = Array.isArray(leaf.value);
  const isForExperts = leaf.path.join(".") === "web.user_agent";
  const choices =
    typeof leaf.value === "boolean" ? ["true", "false"] : choicesOf(leaf.path);
  const isLong = isList || typed.length > ONE_LINE || leaf.value === undefined;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    const value = readValue(typed, leaf.value);
    if (value === null)
      setProblem(
        t(
          typeof leaf.value === "number" || isList
            ? "phones.values.needsNumber"
            : "phones.values.needsText",
        ),
      );
    else void save(leaf.path, value);
  };

  const back = isChanged(phone, leaf.path) ? (
    <Pill
      className="w-full"
      size="lg"
      disabled={busy}
      onClick={() => void save(leaf.path, null)}
    >
      {list
        ? t("phones.values.backList", { name: labels.section(list) })
        : t("phones.values.back")}
    </Pill>
  ) : null;
  const message = problem ? (
    <p role="alert" className="text-ink text-sm break-words">
      {problem}
    </p>
  ) : null;
  const head = (
    <DialogHeader>
      <DialogTitle className="wrap-anywhere">{label}</DialogTitle>
      <DialogDescription
        className={isList || isForExperts ? undefined : "sr-only"}
      >
        {t(
          isList
            ? "phones.values.lines"
            : isForExperts
              ? "phones.values.experts"
              : "phones.values.one",
        )}
      </DialogDescription>
    </DialogHeader>
  );

  if (choices)
    return (
      <div className="flex min-h-0 flex-col gap-4">
        {head}
        <div
          role="radiogroup"
          aria-label={label}
          className="-mx-4 flex min-h-0 flex-col overflow-y-auto"
        >
          {choices.map((choice) => (
            <button
              key={choice}
              type="button"
              role="radio"
              aria-checked={choice === String(leaf.value)}
              disabled={busy}
              data-pressable
              onClick={() =>
                void save(
                  leaf.path,
                  typeof leaf.value === "boolean" ? choice === "true" : choice,
                )
              }
              className="group-row flex min-h-12 w-full items-center justify-between gap-3 px-4 text-left"
            >
              <span className="font-data text-ink text-sm">{choice}</span>
              <SelectMark on={choice === String(leaf.value)} />
            </button>
          ))}
        </div>
        {message}
        {back}
      </div>
    );

  return (
    <form onSubmit={submit} className="flex min-h-0 flex-col gap-4">
      {head}
      <div className="flex items-center gap-3">
        {isLong ? (
          <textarea
            id={id}
            ref={focusOnce}
            rows={isList ? 7 : 4}
            value={typed}
            spellCheck={false}
            autoComplete="off"
            aria-label={label}
            onChange={(event) => setTyped(event.target.value)}
            onKeyDown={(event) => {
              // A text has no second line, so Enter saves it.
              if (event.key === "Enter" && !isList && !event.shiftKey)
                submit(event);
            }}
            className="bg-sunken text-ink font-data w-full min-w-0 resize-none rounded-md px-3.5 py-3 text-sm break-all outline-none"
          />
        ) : (
          <Input
            id={id}
            autoFocus
            value={typed}
            inputMode={typeof leaf.value === "number" ? "decimal" : undefined}
            spellCheck={false}
            autoComplete="off"
            aria-label={label}
            onFocus={(event) => event.target.select()}
            onChange={(event) => setTyped(event.target.value)}
            className="font-data text-sm"
          />
        )}
        {unit && !isList ? (
          <span className="font-data text-muted shrink-0 text-sm">{unit}</span>
        ) : null}
      </div>
      {message}
      <DialogFooter className="flex-col items-stretch">
        <Pill
          type="submit"
          tone="solid"
          size="lg"
          className="w-full"
          disabled={busy}
        >
          {t("phones.save")}
        </Pill>
        {back}
      </DialogFooter>
    </form>
  );
}

function AddForm({
  phone,
  path,
  onClose,
}: {
  phone: Phone;
  path: readonly string[];
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const labels = useLabels();
  const id = useId();
  const [name, setName] = useState("");
  const [typed, setTyped] = useState("");
  const { problem, setProblem, busy, save } = useSave(phone, onClose);

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!name.trim() || !typed.trim()) {
      setProblem(t("phones.values.needsBoth"));
      return;
    }
    void save([...path, name.trim()], readNew(path, typed.trim()));
  };
  return (
    <form onSubmit={submit} className="flex flex-col gap-4">
      <DialogHeader>
        <DialogTitle>{t("phones.values.add")}</DialogTitle>
        <DialogDescription>{labels.section(path)}</DialogDescription>
      </DialogHeader>
      <div className="flex flex-col gap-1.5">
        <label htmlFor={`${id}name`} className="text-muted text-sm">
          {t("phones.values.name")}
        </label>
        <Input
          id={`${id}name`}
          autoFocus
          value={name}
          spellCheck={false}
          autoComplete="off"
          onChange={(event) => setName(event.target.value)}
          className="font-data text-sm"
        />
      </div>
      <div className="flex flex-col gap-1.5">
        <label htmlFor={`${id}value`} className="text-muted text-sm">
          {t("phones.values.value")}
        </label>
        <Input
          id={`${id}value`}
          value={typed}
          spellCheck={false}
          autoComplete="off"
          onChange={(event) => setTyped(event.target.value)}
          className="font-data text-sm"
        />
      </div>
      {problem ? (
        <p role="alert" className="text-ink text-sm break-words">
          {problem}
        </p>
      ) : null}
      <DialogFooter className="flex-col items-stretch">
        <Pill
          type="submit"
          tone="solid"
          size="lg"
          className="w-full"
          disabled={busy}
        >
          {t("phones.save")}
        </Pill>
      </DialogFooter>
    </form>
  );
}

/** Settings and properties are texts. A feature is there or not, or a version. */
function readNew(path: readonly string[], typed: string): Value {
  const [root] = path;
  if (root !== "features" && root !== "graphics") return typed;
  if (typed === "true" || typed === "false") return typed === "true";
  const figure = Number(typed);
  return Number.isFinite(figure) ? figure : typed;
}
