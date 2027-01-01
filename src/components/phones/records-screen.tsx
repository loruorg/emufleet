"use client";

import type { TFunction } from "i18next";
import { type FormEvent, useId, useState } from "react";
import { useTranslation } from "react-i18next";

import { useLast } from "@/components/compat/use-last";
import { Close, Plus } from "@/components/icons";
import { Choice, Toggle } from "@/components/phone/controls";
import { Group, Pill, RoundButton, Screen } from "@/components/phone/screen";
import { change } from "@/components/phones/actions";
import { PhoneGuard } from "@/components/phones/phone-screen";
import {
  appName,
  newRecord,
  RECORD_FIELDS,
  type RecordField,
  type RecordKind,
  type RecordTypes,
  sortedRecords,
  withRecord,
} from "@/components/phones/records-model";
import { ReopenLine } from "@/components/phones/reopen-line";
import {
  fromTimeField,
  shortTime,
  toTimeField,
} from "@/components/phones/time-field";
import { UnseenNote } from "@/components/phones/unseen-note";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { formatElapsed } from "@/lib/format";
import type { Phone, PhoneChanges } from "@/types/phones";

type AnyRecord = RecordTypes[RecordKind];
/** The fields of an entry by name, as the form reads and writes them. */
type Fields = Record<string, unknown>;

export function RecordsScreen({ id, kind }: { id: string; kind: RecordKind }) {
  return (
    <PhoneGuard id={id}>
      {(phone) => <Records phone={phone} kind={kind} />}
    </PhoneGuard>
  );
}

/** `index` is null for a new entry. */
interface Editing {
  index: number | null;
  record: AnyRecord;
}

/** Contacts, messages, calls, the calendar, or other apps: one list for each. */
function Records({ phone, kind }: { phone: Phone; kind: RecordKind }) {
  const { t } = useTranslation();
  const [editing, setEditing] = useState<Editing | null>(null);
  const rows = sortedRecords(kind, phone.device);
  const list: readonly AnyRecord[] = phone.device[kind];
  const save = (next: AnyRecord[]) =>
    change(phone, { [kind]: next } as PhoneChanges);
  const names = new Map(
    phone.device.contacts.flatMap((contact) =>
      contact.numbers.map((number) => [number, contact.name] as const),
    ),
  );
  const add = () =>
    setEditing({ index: null, record: newRecord(kind, Date.now()) });

  return (
    <Screen
      title={t(`phones.records.${kind}.title`)}
      actions={
        rows.length > 0 ? (
          <RoundButton label={t(`phones.records.${kind}.add`)} onClick={add}>
            <Plus className="size-5" />
          </RoundButton>
        ) : null
      }
    >
      <UnseenNote phone={phone} path={kind} />
      {rows.length === 0 ? (
        <div className="flex flex-col items-start gap-4 px-5 pt-1">
          <p className="text-muted max-w-[36ch] text-base text-pretty">
            {t(`phones.records.${kind}.empty`)}
          </p>
          <Pill tone="solid" onClick={add}>
            {t(`phones.records.${kind}.add`)}
          </Pill>
        </div>
      ) : (
        <Group>
          {rows.map(({ record, index }) => {
            const line = lineOf(kind, record, names, t);
            return (
              <div key={`${index}`} className="split-row flex items-center">
                <button
                  type="button"
                  data-pressable
                  onClick={() => setEditing({ index, record })}
                  className="group-row flex min-h-12 min-w-0 flex-1 items-center gap-3 py-2.5 pr-2 pl-4 text-left"
                >
                  <span className="min-w-0 flex-1">
                    <span
                      dir="auto"
                      className="text-ink block text-base leading-5 break-words"
                    >
                      {line.title}
                    </span>
                    {line.note ? (
                      <span
                        dir="auto"
                        className="text-muted mt-0.5 line-clamp-2 block text-xs break-words"
                      >
                        {line.note}
                      </span>
                    ) : null}
                  </span>
                  {line.detail ? (
                    <span className="font-data text-muted shrink-0 text-xs">
                      {line.detail}
                    </span>
                  ) : null}
                </button>
                <RoundButton
                  label={t("phones.records.remove", { name: line.title })}
                  onClick={() => save(withRecord(list, index, null))}
                  className="text-muted hover:text-ink mr-2"
                >
                  <Close className="size-4" />
                </RoundButton>
              </div>
            );
          })}
        </Group>
      )}
      <ReopenLine phone={phone} />
      <RecordSheet
        kind={kind}
        editing={editing}
        onClose={() => setEditing(null)}
        onSave={(index, record) => save(withRecord(list, index, record))}
      />
    </Screen>
  );
}

interface Line {
  title: string;
  note?: string;
  detail?: string;
}

function lineOf(
  kind: RecordKind,
  record: AnyRecord,
  names: ReadonlyMap<string, string>,
  t: TFunction,
): Line {
  const now = Date.now();
  const nameOf = (number: string) => names.get(number) ?? number;
  switch (kind) {
    case "contacts": {
      const contact = record as RecordTypes["contacts"];
      return {
        title: contact.name,
        note: [...contact.numbers, ...contact.emails].join(", "),
      };
    }
    case "messages": {
      const message = record as RecordTypes["messages"];
      return {
        title: nameOf(message.number),
        note: message.is_sent
          ? t("phones.records.sent", { text: message.text })
          : message.text,
        detail: shortTime(message.at, now),
      };
    }
    case "calls": {
      const call = record as RecordTypes["calls"];
      const word = t(`phones.records.kinds.${call.kind}`);
      return {
        title: nameOf(call.number),
        note:
          call.kind === "missed"
            ? word
            : `${word}, ${formatElapsed(call.seconds * 1000)}`,
        detail: shortTime(call.at, now),
      };
    }
    case "calendar": {
      const event = record as RecordTypes["calendar"];
      return {
        title: event.title,
        note: event.place,
        detail: shortTime(event.starts_at, now),
      };
    }
    case "apps": {
      const app = record as RecordTypes["apps"];
      return {
        title: appName(app),
        note: app.name ? app.package : undefined,
        detail: app.version_name,
      };
    }
  }
}

function RecordSheet({
  kind,
  editing: live,
  onClose,
  onSave,
}: {
  kind: RecordKind;
  editing: Editing | null;
  onClose: () => void;
  onSave: (index: number | null, record: AnyRecord) => void;
}) {
  const editing = useLast(live);
  return (
    <Dialog open={live !== null} onOpenChange={(next) => !next && onClose()}>
      <DialogContent>
        {editing && live ? (
          <RecordForm
            kind={kind}
            editing={editing}
            onClose={onClose}
            onSave={onSave}
          />
        ) : null}
      </DialogContent>
    </Dialog>
  );
}

function RecordForm({
  kind,
  editing,
  onClose,
  onSave,
}: {
  kind: RecordKind;
  editing: Editing;
  onClose: () => void;
  onSave: (index: number | null, record: AnyRecord) => void;
}) {
  const { t } = useTranslation();
  const [fields, setFields] = useState<Fields>({ ...editing.record });
  const [told, setTold] = useState(false);
  const isEmpty = (field: RecordField) =>
    field.isRequired === true && !String(fields[field.name] ?? "").trim();
  const missing = RECORD_FIELDS[kind].find(isEmpty);

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (missing) {
      setTold(true);
      return;
    }
    onClose();
    const tidy = Object.fromEntries(
      Object.entries(fields)
        .map(([name, value]) => [
          name,
          typeof value === "string" ? value.trim() : value,
        ])
        // An empty field that nobody has to fill in is not there.
        .filter(([, value]) => value !== "" && value !== undefined),
    );
    onSave(editing.index, tidy as unknown as AnyRecord);
  };

  return (
    <form onSubmit={submit} className="flex min-h-0 flex-col gap-4">
      <DialogHeader>
        <DialogTitle>
          {t(
            `phones.records.${kind}.${editing.index === null ? "add" : "edit"}`,
          )}
        </DialogTitle>
        <DialogDescription className="sr-only">
          {t(`phones.records.${kind}.title`)}
        </DialogDescription>
      </DialogHeader>
      <div className="-mx-4 flex min-h-0 flex-col gap-3 overflow-y-auto py-1">
        {RECORD_FIELDS[kind].map((field, index) => (
          <FieldInput
            key={field.name}
            field={field}
            autoFocus={index === 0 && editing.index === null}
            isWrong={told && isEmpty(field)}
            value={fields[field.name]}
            onChange={(value) =>
              setFields((old) => ({ ...old, [field.name]: value }))
            }
          />
        ))}
      </div>
      <DialogFooter className="flex-col-reverse items-stretch">
        <Pill tone="ghost" className="h-11 w-full" onClick={onClose}>
          {t("common.buttons.cancel")}
        </Pill>
        <Pill type="submit" tone="solid" size="lg" className="w-full">
          {t("phones.save")}
        </Pill>
      </DialogFooter>
    </form>
  );
}

const CALLS = ["incoming", "outgoing", "missed"] as const;

function FieldInput({
  field,
  value,
  autoFocus,
  isWrong,
  onChange,
}: {
  field: RecordField;
  value: unknown;
  autoFocus: boolean;
  isWrong: boolean;
  onChange: (value: unknown) => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  const label = t(`phones.records.fields.${field.name}`);

  if (field.kind === "switch")
    return (
      <Toggle label={label} checked={value === true} onChange={onChange} />
    );
  if (field.kind === "call")
    return (
      <Choice
        label={label}
        value={String(value)}
        choices={CALLS.map((key) => ({
          key,
          label: t(`phones.records.kinds.${key}`),
        }))}
        onChange={onChange}
      />
    );

  const area = field.kind === "long" || field.kind === "lines";
  return (
    <div className="flex flex-col gap-1.5 px-4">
      <label htmlFor={id} className="text-muted text-sm">
        {label}
      </label>
      {area ? (
        <textarea
          id={id}
          rows={field.kind === "long" ? 3 : 2}
          value={Array.isArray(value) ? value.join("\n") : String(value ?? "")}
          placeholder={field.placeholder}
          aria-invalid={isWrong || undefined}
          onChange={(event) =>
            onChange(
              field.kind === "long"
                ? event.target.value
                : event.target.value.split("\n"),
            )
          }
          onBlur={() =>
            Array.isArray(value)
              ? onChange(
                  value.map((line) => String(line).trim()).filter(Boolean),
                )
              : undefined
          }
          className="bg-sunken text-ink placeholder:text-muted w-full resize-none rounded-md px-3.5 py-2.5 text-base outline-none"
        />
      ) : (
        <Input
          id={id}
          autoFocus={autoFocus}
          autoComplete="off"
          type={
            field.kind === "time"
              ? "datetime-local"
              : field.kind === "number"
                ? "number"
                : "text"
          }
          min={field.kind === "number" ? 0 : undefined}
          value={
            field.kind === "time" && typeof value === "number"
              ? toTimeField(value)
              : String(value ?? "")
          }
          placeholder={field.placeholder}
          aria-invalid={isWrong || undefined}
          onChange={(event) => {
            const text = event.target.value;
            if (field.kind === "time") {
              const at = fromTimeField(text);
              if (at !== null) onChange(at);
            } else if (field.kind === "number") onChange(Number(text));
            else onChange(text);
          }}
        />
      )}
      {isWrong ? (
        <p role="alert" className="text-ink text-sm">
          {t("phones.records.missing", { field: label })}
        </p>
      ) : null}
    </div>
  );
}
