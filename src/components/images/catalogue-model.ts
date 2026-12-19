import type { TFunction } from "i18next";

import { androidName } from "@/lib/android";
import { apiLevelLabel, type SystemImage } from "@/types/sdk";

/**
 * Pure reads over the image catalogue: how levels sort, how images group into
 * Android versions, and which one image a person should take.
 *
 * Kept free of React so every screen of the library sorts and recommends the
 * same way.
 */

/* -------------------------------------------------------------------------
 * Levels
 * ---------------------------------------------------------------------- */

interface LevelParts {
  /** `null` for a codename such as `CANARY`. */
  major: number | null;
  minor: number;
  /** SDK extension level, `0` for the base release. */
  ext: number;
  preview: boolean;
}

const LEVEL = /^(\d+)(?:\.(\d+))?(?:-ext(\d+))?(?:-(.+))?$/;

function levelParts(image: SystemImage): LevelParts {
  const match = LEVEL.exec(apiLevelLabel(image.api_level));
  if (!match) {
    return { major: image.api_major, minor: 0, ext: 0, preview: true };
  }
  return {
    major: Number(match[1]),
    minor: match[2] ? Number(match[2]) : 0,
    ext: match[3] ? Number(match[3]) : 0,
    preview: image.preview || Boolean(match[4]),
  };
}

/**
 * Newest first. A stable release sorts above a preview of the same major, and
 * a base level above its SDK-extension variants, because the base is what
 * most apps target.
 */
export function compareLevels(a: SystemImage, b: SystemImage): number {
  const x = levelParts(a);
  const y = levelParts(b);
  // A codename has no number and is the newest thing published.
  const xMajor = x.major ?? Number.MAX_SAFE_INTEGER;
  const yMajor = y.major ?? Number.MAX_SAFE_INTEGER;
  if (xMajor !== yMajor) return yMajor - xMajor;
  if (x.preview !== y.preview) return x.preview ? 1 : -1;
  if ((x.ext === 0) !== (y.ext === 0)) return x.ext === 0 ? -1 : 1;
  return y.minor - x.minor || y.ext - x.ext;
}

/* -------------------------------------------------------------------------
 * Tags and ABIs
 * ---------------------------------------------------------------------- */

const TAG_RANK: Record<string, number> = {
  google_apis: 0,
  google_apis_playstore: 1,
  default: 2,
  google_atd: 3,
  aosp_atd: 4,
  google_apis_ps16k: 5,
  google_apis_playstore_ps16k: 6,
};

export function compareTags(a: string, b: string): number {
  return (TAG_RANK[a] ?? 50) - (TAG_RANK[b] ?? 50) || a.localeCompare(b);
}

/** A readable variant name, falling back to the raw tag. */
export function tagLabel(tag: string, t: TFunction): string {
  return t(`library.tags.${tag}`, { defaultValue: tag });
}

/** What the variant is for, in a few words. Empty when unknown. */
export function tagNote(tag: string, t: TFunction): string {
  return t(`library.tagNotes.${tag}`, { defaultValue: "" });
}

/** The ABI a host runs natively, from the arch the backend reports. */
export function abiForArch(arch: string | null | undefined): string | null {
  if (arch === "aarch64") return "arm64-v8a";
  if (arch === "x64") return "x86_64";
  return null;
}

/* -------------------------------------------------------------------------
 * Android versions
 * ---------------------------------------------------------------------- */

export interface VersionGroup {
  /** Route key: the major as text, or the codename. */
  key: string;
  major: number | null;
  /** True when every image in the version is a preview. */
  preview: boolean;
  /** Newest level first, then by variant. */
  images: SystemImage[];
  installed: number;
  updates: number;
  /** Bytes on disk across the installed images. */
  bytes: number;
}

export function versionKey(image: SystemImage): string {
  return image.api_major === null
    ? apiLevelLabel(image.api_level)
    : String(image.api_major);
}

/** `Android 16`, or the codename for a release with no number. */
export function versionName(group: Pick<VersionGroup, "key" | "major">) {
  if (group.major !== null) return androidName(group.major);
  const word = group.key.toLowerCase();
  return word.charAt(0).toUpperCase() + word.slice(1);
}

/** The level and tag order every list in the library shares. */
export function compareImages(a: SystemImage, b: SystemImage): number {
  return (
    compareLevels(a, b) ||
    compareTags(a.tag, b.tag) ||
    a.abi.localeCompare(b.abi)
  );
}

/** Stable versions newest first, then the preview-only ones. */
export function groupByVersion(images: SystemImage[]): VersionGroup[] {
  const map = new Map<string, VersionGroup>();
  for (const image of images) {
    const key = versionKey(image);
    let group = map.get(key);
    if (!group) {
      group = {
        key,
        major: image.api_major,
        preview: true,
        images: [],
        installed: 0,
        updates: 0,
        bytes: 0,
      };
      map.set(key, group);
    }
    group.images.push(image);
    if (!levelParts(image).preview) group.preview = false;
    if (image.installed) {
      group.installed += 1;
      group.bytes += image.size_bytes ?? 0;
    }
    if (image.update_available) group.updates += 1;
  }
  return [...map.values()]
    .map((group) => ({ ...group, images: group.images.sort(compareImages) }))
    .sort(
      (a, b) =>
        Number(a.preview) - Number(b.preview) ||
        (b.major ?? Number.MAX_SAFE_INTEGER) -
          (a.major ?? Number.MAX_SAFE_INTEGER) ||
        b.key.localeCompare(a.key),
    );
}

/** One level inside a version, for the version screen's groups. */
export interface LevelGroup {
  label: string;
  preview: boolean;
  images: SystemImage[];
}

export function groupByLevel(images: SystemImage[]): LevelGroup[] {
  const map = new Map<string, LevelGroup>();
  for (const image of [...images].sort(compareImages)) {
    const label = apiLevelLabel(image.api_level);
    const group = map.get(label);
    if (group) group.images.push(image);
    else
      map.set(label, {
        label,
        preview: levelParts(image).preview,
        images: [image],
      });
  }
  return [...map.values()];
}

/* -------------------------------------------------------------------------
 * The recommendation
 * ---------------------------------------------------------------------- */

/**
 * The image to take from one version: Google APIs on the ABI this host runs
 * natively. An installed match wins over a newer download, so the card shows
 * what is already here rather than pushing a second copy.
 */
export function recommendedImage(
  images: SystemImage[],
  hostAbi: string | null,
): SystemImage | null {
  if (!hostAbi) return null;
  const native = images.filter(
    (image) => image.abi === hostAbi && image.installable_here,
  );
  const stable = native.filter((image) => !levelParts(image).preview);
  const pool = stable.length > 0 ? stable : native;
  const ranked = [...pool].sort(
    (a, b) => compareTags(a.tag, b.tag) || compareLevels(a, b),
  );
  const best = ranked[0];
  if (!best) return null;
  const sameTag = ranked.filter((image) => image.tag === best.tag);
  return sameTag.find((image) => image.installed) ?? sameTag[0] ?? null;
}

/** A level's display text: `API 36.1`. */
export function levelLabel(image: SystemImage): string {
  return `API ${apiLevelLabel(image.api_level)}`;
}
