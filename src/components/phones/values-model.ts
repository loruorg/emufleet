/**
 * Pure rules for the list of everything that an app reads: how the values of a
 * phone become rows, what a row is called, and how its text is read back.
 */

import { isListed, type Phone, type PhoneDevice } from "../../types/phones.ts";

/** The groups of the list, with the parts of `Phone.device` in each. */
export const VALUE_GROUPS = {
  identity: ["identity"],
  build: ["build"],
  hardware: ["processor", "memory"],
  graphics: ["graphics"],
  screen: ["screen"],
  battery: ["battery"],
  place: ["place"],
  network: ["network"],
  sim: ["sim"],
  sensors: ["sensors"],
  cameras: ["cameras"],
  sound: ["audio", "codecs"],
  bluetooth: ["bluetooth"],
  features: ["features"],
  region: ["region", "clock"],
  web: ["web"],
  settings: ["settings"],
} as const satisfies Record<string, readonly (keyof PhoneDevice)[]>;
export type ValueGroup = keyof typeof VALUE_GROUPS;
export const GROUP_ORDER = Object.keys(VALUE_GROUPS) as ValueGroup[];

export type Plain = string | number | boolean;
export type Value = Plain | Plain[];

/** One value. `value` is undefined when the phone makes it from the rest. */
export interface Leaf {
  kind: "value";
  path: string[];
  value: Value | undefined;
}
/** One thing of a list, such as a sensor. It has a screen of its own. */
export interface Item {
  kind: "item";
  path: string[];
  title: string;
  note: string;
}
type Entry = Leaf | Item;

export interface Section {
  /** The path of the object that the entries are in. */
  path: string[];
  entries: Entry[];
}

/** What a person looks for first. The backend sends names by the alphabet. */
const ORDER = [
  "brand",
  "manufacturer",
  "model",
  "name",
  "serial",
  "android_id",
  "device",
  "product",
  "display",
  "id",
  "security_patch",
  "fingerprint",
  "incremental",
  "kernel_release",
  "abis",
  "total_bytes",
  "available_bytes",
  "storage_total_bytes",
  "storage_free_bytes",
  "vendor",
  "renderer",
  "version",
  "width",
  "height",
  "density",
  "x_dpi",
  "y_dpi",
  "refresh_rate",
  "refresh_rates",
  "percent",
  "status",
  "plugged",
  "is_power_save",
  "health",
  "temperature",
  "capacity_mah",
  "cycles",
  "voltage_mv",
  "current_ma",
  "is_on",
  "latitude",
  "longitude",
  "altitude",
  "accuracy",
  "kind",
  "addresses",
  "ssid",
  "bssid",
  "type",
  "state",
  "operator_name",
  "operator",
  "number",
  "imei",
  "imsi",
  "iccid",
  "locale",
  "time_zone",
  "is_24_hour",
  "font_scale",
];
const rank = (name: string) => {
  const at = ORDER.indexOf(name);
  return at < 0 ? ORDER.length : at;
};

/** Lists of things and not of texts, also while they are empty. */
const THINGS = new Set([
  "sensors",
  "cameras",
  "codecs",
  "processor.cores",
  "bluetooth.paired",
  "network.wifi.nearby",
]);

/** Values that are absent while they follow from the rest of the phone. */
const DERIVED: Record<string, readonly string[]> = {
  web: ["user_agent"],
};

/** Objects whose names are data, so a person can add one. */
const OPEN = [
  /^features$/,
  /^settings\.(global|secure|system)$/,
  /^build\.properties\.\w+$/,
  /^graphics\.limits$/,
];
export const isOpenObject = (path: readonly string[]) =>
  OPEN.some((pattern) => pattern.test(path.join(".")));

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);
const isPlain = (value: unknown): value is Plain =>
  ["string", "number", "boolean"].includes(typeof value);

function at(device: PhoneDevice, path: readonly string[]): unknown {
  return path.reduce<unknown>(
    (value, key) =>
      Array.isArray(value)
        ? value[Number(key)]
        : isObject(value)
          ? value[key]
          : undefined,
    device,
  );
}

const text = (value: unknown) => (isPlain(value) ? String(value) : "");

function itemAt(path: string[], value: Record<string, unknown>): Item {
  const title =
    text(value.name) ||
    text(value.facing) ||
    text(value.ssid) ||
    text(value.part);
  const note = Array.isArray(value.types)
    ? value.types.map(text).join(", ")
    : text(value.type) || text(value.address) || text(value.bssid);
  const size =
    isPlain(value.width) && isPlain(value.height)
      ? `${value.width} × ${value.height}`
      : isPlain(value.max_khz)
        ? `${Number(value.max_khz) / 1000} MHz`
        : "";
  return { kind: "item", path, title, note: note || size };
}

/** The rows at a path: its own values first, then one section for each part. */
export function sectionsAt(
  device: PhoneDevice,
  path: readonly string[],
): Section[] {
  const value = at(device, path);
  const own: Entry[] = [];
  const parts: Section[] = [];
  const add = (key: string, entry: unknown) => {
    const here = [...path, key];
    if (isPlain(entry)) own.push({ kind: "value", path: here, value: entry });
    else if (Array.isArray(entry)) {
      if (entry.length === 0 && THINGS.has(here.join("."))) return;
      if (entry.every(isPlain))
        own.push({ kind: "value", path: here, value: entry as Plain[] });
      else parts.push(...sectionsAt(device, here));
    } else if (isObject(entry)) parts.push(...sectionsAt(device, here));
  };
  if (Array.isArray(value)) {
    for (const [index, entry] of value.entries())
      if (isObject(entry)) own.push(itemAt([...path, String(index)], entry));
      else add(String(index), entry);
  } else if (isObject(value)) {
    // Names that are data keep the order of the alphabet.
    const named = Object.entries(value);
    if (!isOpenObject(path)) named.sort(([a], [b]) => rank(a) - rank(b));
    for (const [key, entry] of named) add(key, entry);
    for (const key of DERIVED[path.join(".")] ?? [])
      if (value[key] === undefined)
        own.push({ kind: "value", path: [...path, key], value: undefined });
  }
  const section = { path: [...path], entries: own };
  return own.length > 0 || isOpenObject(path) ? [section, ...parts] : parts;
}

/** Every value below some paths, also those of the things in lists. */
function leavesAt(device: PhoneDevice, path: readonly string[]): Leaf[] {
  return sectionsAt(device, path).flatMap((section) =>
    section.entries.flatMap((entry) =>
      entry.kind === "value" ? [entry] : leavesAt(device, entry.path),
    ),
  );
}

export function groupLeaves(device: PhoneDevice, group: ValueGroup): Leaf[] {
  return VALUE_GROUPS[group].flatMap((key) => leavesAt(device, [key]));
}

/** The user changed this value, or the list that it is in. */
export function isChanged(phone: Phone, path: readonly string[]): boolean {
  return isListed(phone.changed, path.join("."));
}

export function isUnseen(phone: Phone, path: readonly string[]): boolean {
  return isListed(phone.unseen, path.join("."));
}

/* -------------------------------------------------------------------------
 * Words and figures
 * ---------------------------------------------------------------------- */

/** The unit is in the name of a value, as in `voltage_mv`. */
const UNITS: readonly [string, string][] = [
  ["_bytes", "bytes"],
  ["_mah", "mAh"],
  ["_dbm", "dBm"],
  ["_mbps", "Mbit/s"],
  ["_khz", "kHz"],
  ["_mhz", "MHz"],
  ["_mv", "mV"],
  ["_ma", "mA"],
  ["_mb", "MB"],
  ["_ms", "ms"],
  ["_us", "µs"],
];
const OWN_UNITS: Record<string, string> = {
  "battery.percent": "%",
  "battery.temperature": "°C",
  "place.altitude": "m",
  "place.accuracy": "m",
  "place.vertical_accuracy": "m",
  "place.speed": "m/s",
  "place.bearing": "°",
  "screen.width": "px",
  "screen.height": "px",
  "screen.corner_radius": "px",
  "screen.status_bar_height": "px",
  "screen.navigation_bar_height": "px",
  "screen.refresh_rate": "Hz",
  "screen.refresh_rates": "Hz",
  "audio.sample_rate": "Hz",
};

export function unitOf(path: readonly string[]): string | null {
  const own = OWN_UNITS[path.join(".")];
  if (own) return own;
  const name = path.at(-1) ?? "";
  return UNITS.find(([ending]) => name.endsWith(ending))?.[1] ?? null;
}

const GIB = 1024 ** 3;

/** The same value for a person, when the figure says little. */
export function readable(leaf: Leaf): string | null {
  const name = leaf.path.at(-1) ?? "";
  if (typeof leaf.value !== "number") return null;
  if (name.endsWith("_bytes")) return `${(leaf.value / GIB).toFixed(1)} GB`;
  if (name === "time" || name.endsWith("_at"))
    return new Date(leaf.value).toISOString().slice(0, 16).replace("T", " ");
  return null;
}

/** As an app reads it. */
export function writeValue(value: Value | undefined): string {
  if (value === undefined) return "";
  return Array.isArray(value) ? value.join("\n") : String(value);
}

const CHOICES: Record<string, readonly string[]> = {
  "battery.status": ["charging", "discharging", "full", "not_charging"],
  "battery.plugged": ["none", "ac", "usb", "wireless"],
  "battery.health": ["good", "overheat", "dead", "over_voltage", "cold"],
  "network.kind": ["wifi", "mobile", "ethernet", "none"],
  "network.wifi.standard": ["n", "ac", "ax", "be"],
  "network.wifi.security": ["open", "wpa2", "wpa3"],
  "network.mobile.type": ["2g", "3g", "lte", "5g"],
  "sim.state": ["ready", "absent", "pin_required"],
  "cameras.*.facing": ["back", "front", "external"],
  "cameras.*.level": ["limited", "full", "level_3", "external"],
  "bluetooth.paired.*.kind": [
    "headset",
    "speaker",
    "watch",
    "car",
    "computer",
    "phone",
    "keyboard",
    "other",
  ],
};

/** The only values that are possible, or null for a free one. */
export function choicesOf(path: readonly string[]): readonly string[] | null {
  const key = path.map((part) => (/^\d+$/.test(part) ? "*" : part)).join(".");
  return CHOICES[key] ?? null;
}

/** What was typed, in the type of the old value. Null when it is none. */
export function readValue(typed: string, old: Value | undefined): Value | null {
  const line = typed.trim();
  if (Array.isArray(old)) {
    const lines = typed
      .split("\n")
      .map((entry) => entry.trim())
      .filter(Boolean);
    if (old.length === 0 || typeof old[0] !== "number") return lines;
    const figures = lines.map(Number);
    return figures.every(Number.isFinite) ? figures : null;
  }
  if (typeof old === "number") {
    const figure = Number(line.replace(",", "."));
    return line !== "" && Number.isFinite(figure) ? figure : null;
  }
  if (typeof old === "boolean")
    return line === "true" ? true : line === "false" ? false : null;
  return line === "" ? null : line;
}
