/**
 * The lists that a phone has saved, and the other apps on it: what one entry
 * asks for, and the two lines that it shows.
 */

import type {
  PhoneCalendarEvent,
  PhoneCall,
  PhoneContact,
  PhoneDevice,
  PhoneMessage,
  PhoneOtherApp,
} from "@/types/phones";

export interface RecordTypes {
  contacts: PhoneContact;
  messages: PhoneMessage;
  calls: PhoneCall;
  calendar: PhoneCalendarEvent;
  apps: PhoneOtherApp;
}
export type RecordKind = keyof RecordTypes;

type FieldKind =
  "text" | "long" | "lines" | "time" | "switch" | "number" | "call";

export interface RecordField {
  name: string;
  kind: FieldKind;
  isRequired?: boolean;
  placeholder?: string;
}

export const RECORD_FIELDS: Record<RecordKind, readonly RecordField[]> = {
  contacts: [
    { name: "name", kind: "text", isRequired: true },
    { name: "numbers", kind: "lines", placeholder: "+49 30 901820" },
    { name: "emails", kind: "lines" },
  ],
  messages: [
    { name: "number", kind: "text", isRequired: true },
    { name: "text", kind: "long", isRequired: true },
    { name: "at", kind: "time" },
    { name: "is_sent", kind: "switch" },
    { name: "is_read", kind: "switch" },
  ],
  calls: [
    { name: "number", kind: "text", isRequired: true },
    { name: "kind", kind: "call" },
    { name: "at", kind: "time" },
    { name: "seconds", kind: "number" },
  ],
  calendar: [
    { name: "title", kind: "text", isRequired: true },
    { name: "starts_at", kind: "time" },
    { name: "ends_at", kind: "time" },
    { name: "is_all_day", kind: "switch" },
    { name: "place", kind: "text" },
  ],
  apps: [
    {
      name: "package",
      kind: "text",
      isRequired: true,
      placeholder: "org.example.app",
    },
    { name: "name", kind: "text" },
    { name: "version_name", kind: "text", placeholder: "1.0" },
    { name: "installer", kind: "text", placeholder: "com.android.vending" },
  ],
};

const HOUR = 3_600_000;

/** A new entry. Only what it is about is still open. */
export function newRecord<K extends RecordKind>(
  kind: K,
  now: number,
): RecordTypes[K] {
  const hour = Math.ceil(now / HOUR) * HOUR;
  const made: RecordTypes = {
    contacts: { name: "", numbers: [], emails: [] },
    messages: { number: "", text: "", at: now, is_sent: false, is_read: true },
    calls: { number: "", at: now, seconds: 60, kind: "incoming" },
    calendar: {
      title: "",
      starts_at: hour,
      ends_at: hour + HOUR,
      is_all_day: false,
    },
    apps: { package: "", installed_at: now, updated_at: now },
  };
  return made[kind];
}

/** In the order that the app of the phone would show it. */
export function sortedRecords<K extends RecordKind>(
  kind: K,
  device: PhoneDevice,
): { record: RecordTypes[K]; index: number }[] {
  const list = device[kind] as unknown as RecordTypes[K][];
  const rows = list.map((record, index) => ({ record, index }));
  const compare: {
    [Kind in RecordKind]: (
      a: RecordTypes[Kind],
      b: RecordTypes[Kind],
    ) => number;
  } = {
    contacts: (a, b) => a.name.localeCompare(b.name),
    messages: (a, b) => b.at - a.at,
    calls: (a, b) => b.at - a.at,
    calendar: (a, b) => a.starts_at - b.starts_at,
    apps: (a, b) => appName(a).localeCompare(appName(b)),
  };
  return rows.sort((a, b) => compare[kind](a.record, b.record));
}

export const appName = (app: PhoneOtherApp) => app.name || app.package;

/** The list with one entry changed, added (`index` null) or taken out. */
export function withRecord<T>(
  list: readonly T[],
  index: number | null,
  record: T | null,
): T[] {
  if (index === null) return record === null ? [...list] : [...list, record];
  return record === null
    ? list.filter((_, at) => at !== index)
    : list.map((entry, at) => (at === index ? record : entry));
}
