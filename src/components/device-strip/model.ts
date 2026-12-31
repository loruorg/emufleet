/** The keys of a device, in the order of the strip, in groups. */
export const KEY_GROUPS = [
  ["power", "volumeUp", "volumeDown", "rotate", "screenshot"],
  ["back", "home", "overview"],
] as const;

export type KeyId = (typeof KEY_GROUPS)[number][number];

/** The sizes of a strip in CSS pixels, as `device-strip.css` draws them. */
const PAD = 4;
const KEY = 36;
const SMALL = 28;
const SPACE = 2;
const GROUP = 12;

/**
 * The keys that go into the menu when the strip is too short, first to last.
 * Rotate and Back stay longest: they are the way out of a sideways screen
 * and of an app.
 */
const FOLD_ORDER: readonly (readonly KeyId[])[] = [
  ["screenshot"],
  ["volumeUp", "volumeDown"],
  ["overview"],
  ["power"],
  ["home"],
  ["rotate"],
  ["back"],
];

function row(count: number, size: number): number {
  return count * size + (count - 1) * SPACE;
}

/** The length of a window's strip: Close and Minimize, the keys, and More. */
export function stripLength(groups: readonly (readonly KeyId[])[]): number {
  const keys = groups
    .filter((group) => group.length > 0)
    .reduce((sum, group) => sum + GROUP + row(group.length, KEY), 0);
  return 2 * PAD + row(2, SMALL) + keys + GROUP + KEY;
}

export interface FoldedKeys {
  shown: KeyId[][];
  /** The keys that did not fit, in strip order. */
  folded: KeyId[];
}

/** The keys that fit a strip of this length. The others go into the menu. */
export function foldKeys(length: number): FoldedKeys {
  const out = new Set<KeyId>();
  const shown = () =>
    KEY_GROUPS.map((group) => group.filter((key) => !out.has(key))).filter(
      (group) => group.length > 0,
    );
  for (const keys of FOLD_ORDER) {
    if (stripLength(shown()) <= length) break;
    for (const key of keys) out.add(key);
  }
  return {
    shown: shown(),
    folded: KEY_GROUPS.flat().filter((key) => out.has(key)),
  };
}
