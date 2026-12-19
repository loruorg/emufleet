/**
 * The catalog's real numbers, turned into shapes.
 *
 * Every preset carries a genuine resolution and density, so the physical size
 * of its screen is derivable: `inches = pixels / dpi`. The preview builds the
 * slab from that size at one shared scale, so a tablet really is bigger than a
 * phone and the shape that morphs between two presets carries the difference.
 */

import type { SlabSize } from "@/components/phone/stage/slab";
import type { DevicePreset } from "@/types/device";

export interface PhysicalSize {
  widthIn: number;
  heightIn: number;
  diagonalIn: number;
}

export interface Box {
  width: number;
  height: number;
}

/** Real screen size in inches, from the preset's own pixels and density. */
export function physicalSize(preset: DevicePreset): PhysicalSize {
  const density = preset.density > 0 ? preset.density : 160;
  const widthIn = preset.width / density;
  const heightIn = preset.height / density;
  return {
    widthIn,
    heightIn,
    diagonalIn: Math.hypot(widthIn, heightIn),
  };
}

/** Centimetres of real device per scene unit. A phone stands about 2.2 units tall. */
export const CM_PER_UNIT = 7;
/** `slab.ts` insets the screen by 4.5% of the body width on every side. */
export const BEZEL_SHARE = 0.045;

/**
 * The body that holds this screen, in scene units. The screen is the measured
 * part; the body adds the bezel `slab.ts` draws around it, so the glass on the
 * slab is the real screen at the shared scale.
 */
export function bodySizeFor(preset: DevicePreset | null): SlabSize {
  if (!preset) return { width: 1.02, height: 2.2 };
  const { widthIn, heightIn } = physicalSize(preset);
  const screenW = (widthIn * 2.54) / CM_PER_UNIT;
  const screenH = (heightIn * 2.54) / CM_PER_UNIT;
  const width = screenW / (1 - 2 * BEZEL_SHARE);
  const height = screenH + 2 * BEZEL_SHARE * width;
  // Rounded so the geometry cache in slab.ts holds one entry per shape.
  return {
    width: Math.round(width * 1000) / 1000,
    height: Math.round(height * 1000) / 1000,
  };
}

/** Screen edge lengths in millimetres, for the dimension lines. */
export function screenMm(preset: DevicePreset): {
  width: number;
  height: number;
} {
  const { widthIn, heightIn } = physicalSize(preset);
  return { width: widthIn * 25.4, height: heightIn * 25.4 };
}

/**
 * The row glyph: the preset's true aspect ratio fitted into `max`.
 *
 * A phone comes out tall and narrow, a tablet wide, an unfolded book almost
 * square, so a row reads as a shape before it reads as a name.
 */
export function fitBox(
  width: number,
  height: number,
  max: number,
  min = 4,
): Box {
  if (!(width > 0) || !(height > 0)) return { width: min, height: max };
  const ratio = width / height;
  const box =
    ratio >= 1
      ? { width: max, height: max / ratio }
      : { width: max * ratio, height: max };
  return {
    width: Math.max(min, Math.round(box.width)),
    height: Math.max(min, Math.round(box.height)),
  };
}

/** `Google Pixel 9 Pro (2024)` → `Google Pixel 9 Pro`. */
export function modelName(preset: DevicePreset): string {
  return preset.display_name.replace(/\s*\(\d{4}\)\s*$/, "").trim();
}

/**
 * A device name wants the device, not the release year, so the suffix comes
 * off and a repeat gets a numeric tail rather than a collision.
 */
export function defaultDeviceName(
  preset: DevicePreset,
  taken: readonly string[],
): string {
  const base = modelName(preset);
  const used = new Set(taken.map((name) => name.trim().toLowerCase()));
  if (!used.has(base.toLowerCase())) return base;
  for (let n = 2; n < 999; n += 1) {
    const candidate = `${base} ${n}`;
    if (!used.has(candidate.toLowerCase())) return candidate;
  }
  return base;
}

/** Lower-cased haystack for one preset, built once per catalog load. */
export function searchKey(preset: DevicePreset): string {
  return `${preset.display_name} ${preset.brand} ${preset.avd_device_id} ${preset.width}x${preset.height}`.toLowerCase();
}

/**
 * Every space-separated term has to appear somewhere in the row, so
 * `pixel fold` finds the Pixel Fold and `samsung tab` the Galaxy Tabs.
 */
export function matchesQuery(key: string, query: string): boolean {
  const terms = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (terms.length === 0) return true;
  return terms.every((term) => key.includes(term));
}
