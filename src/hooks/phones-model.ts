/**
 * Pure rules for phones: what a change does to the values on screen before the
 * backend has answered, and how a value is found by its path.
 */

import type { Phone, PhoneChanges, PhoneDevice } from "@/types/phones";

type Json = unknown;
type Tree = Record<string, Json>;

function isTree(value: Json): value is Tree {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/**
 * The values with a change over them. Objects merge and lists are replaced. A
 * `null` asks for the own value of the phone, which only the backend knows, so
 * the old one stays until it answers.
 */
export function mergeChanges<Value>(value: Value, change: Json): Value {
  if (change === null || change === undefined) return value;
  if (!isTree(value) || !isTree(change)) return change as Value;
  const next: Tree = { ...value };
  for (const [key, part] of Object.entries(change))
    next[key] = mergeChanges(next[key], part);
  return next as Value;
}

/** Two changes as one. The later one wins, also when it is a `null`. */
export function joinChanges(
  first: PhoneChanges,
  second: PhoneChanges,
): PhoneChanges {
  const join = (a: Json, b: Json): Json => {
    if (!isTree(a) || !isTree(b)) return b;
    const next: Tree = { ...a };
    for (const [key, part] of Object.entries(b))
      next[key] = key in next ? join(next[key], part) : part;
    return next;
  };
  return join(first, second) as PhoneChanges;
}

/** The value at a path such as `battery.percent` or `sensors.2.name`. */
export function valueAt(device: PhoneDevice, path: readonly string[]): Json {
  let value: Json = device;
  for (const key of path) {
    if (Array.isArray(value)) value = value[Number(key)];
    else if (isTree(value)) value = value[key];
    else return undefined;
  }
  return value;
}

/**
 * The change that puts `value` at a path. A list goes as a whole, so a path
 * into a list sends that list with one part of it new.
 */
export function changeAt(
  device: PhoneDevice,
  path: readonly string[],
  value: Json,
): PhoneChanges {
  const list = listAbove(device, path);
  const target = list ?? path;
  const last =
    list && value !== null
      ? replaceIn(valueAt(device, list), path.slice(list.length), value)
      : value;
  return target.reduceRight<Json>(
    (inner, key) => ({ [key]: inner }),
    last,
  ) as PhoneChanges;
}

/** The path of the first list that a path goes through, or null. */
export function listAbove(
  device: PhoneDevice,
  path: readonly string[],
): string[] | null {
  for (let length = 1; length < path.length; length += 1) {
    const above = path.slice(0, length);
    if (Array.isArray(valueAt(device, above))) return above;
  }
  return null;
}

function replaceIn(tree: Json, path: readonly string[], value: Json): Json {
  const [key, ...rest] = path;
  if (key === undefined) return value;
  if (Array.isArray(tree))
    return tree.map((entry, index) =>
      index === Number(key) ? replaceIn(entry, rest, value) : entry,
    );
  return isTree(tree)
    ? { ...tree, [key]: replaceIn(tree[key], rest, value) }
    : tree;
}

/** The oldest first, so a new phone lands at the end. */
function byAge(a: Phone, b: Phone): number {
  return a.createdAt - b.createdAt || a.id.localeCompare(b.id);
}

export function putPhone(phones: Phone[], phone: Phone): Phone[] {
  const others = phones.filter((entry) => entry.id !== phone.id);
  return [...others, phone].sort(byAge);
}

/** The phone to show: the chosen one, or the oldest when that one is gone. */
export function shownPhone(
  phones: readonly Phone[],
  chosen: string | null,
): Phone | null {
  return phones.find((phone) => phone.id === chosen) ?? phones[0] ?? null;
}
