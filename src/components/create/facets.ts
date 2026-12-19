/**
 * Turning 360 catalog rows into something a person can narrow down.
 *
 * The catalog is flat and the brand field is a slug (`black-shark`), so both
 * the facets and their labels are derived here rather than hard-coded: the
 * marketing spelling of a brand is recovered from the presets' own display
 * names, which means a new brand added in Rust arrives correctly cased with no
 * frontend edit.
 */

import { matchesQuery, searchKey } from "@/components/create/geometry";
import type { DevicePreset } from "@/types/device";

export type FormFactor = DevicePreset["form_factor"];
export const FORM_FACTORS: readonly FormFactor[] = [
  "phone",
  "tablet",
  "foldable",
];

export interface BrandFacet {
  slug: string;
  label: string;
  count: number;
}

export interface Facets {
  brands: BrandFacet[];
  /** How many presets each form factor holds, across every brand. */
  forms: Record<FormFactor, number>;
  total: number;
}

/** The sentinel the brand Select uses; Radix cannot carry an empty value. */
export const ALL_BRANDS = "all";

/**
 * `black-shark` → `Black Shark`, read off `Black Shark 5 Pro (2022)`.
 *
 * Walks the display name word by word while the accumulated letters are still
 * a prefix of the slug, so a two-word brand keeps both words and a one-word
 * brand does not swallow the model number.
 */
export function brandLabel(slug: string, sample: string | undefined): string {
  const letters = slug.replace(/[^a-z0-9]/g, "");
  if (sample) {
    const words = sample.split(/\s+/);
    const taken: string[] = [];
    let joined = "";
    for (const word of words) {
      const next = joined + word.toLowerCase().replace(/[^a-z0-9]/g, "");
      if (!letters.startsWith(next)) break;
      taken.push(word);
      joined = next;
      if (joined === letters) break;
    }
    if (joined === letters && taken.length > 0) return taken.join(" ");
  }
  return slug
    .split("-")
    .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
    .join(" ");
}

/** Brand and form-factor counts for the whole catalog. */
export function buildFacets(presets: readonly DevicePreset[]): Facets {
  const byBrand = new Map<string, { count: number; sample: string }>();
  const forms: Record<FormFactor, number> = {
    phone: 0,
    tablet: 0,
    foldable: 0,
  };

  for (const preset of presets) {
    const entry = byBrand.get(preset.brand);
    if (entry) entry.count += 1;
    else byBrand.set(preset.brand, { count: 1, sample: preset.display_name });
    forms[preset.form_factor] += 1;
  }

  const brands = [...byBrand.entries()]
    .map(([slug, { count, sample }]) => ({
      slug,
      label: brandLabel(slug, sample),
      count,
    }))
    .sort((a, b) => a.label.localeCompare(b.label));

  return { brands, forms, total: presets.length };
}

export interface Filters {
  query: string;
  brand: string;
  form: FormFactor | null;
}

export const NO_FILTERS: Filters = {
  query: "",
  brand: ALL_BRANDS,
  form: null,
};

export function filtersAreEmpty(filters: Filters): boolean {
  return (
    filters.query.trim().length === 0 &&
    filters.brand === ALL_BRANDS &&
    filters.form === null
  );
}

/** Apply all three filters. Search keys are built once by the caller. */
export function filterPresets(
  presets: readonly DevicePreset[],
  keys: ReadonlyMap<string, string>,
  filters: Filters,
): DevicePreset[] {
  const query = filters.query.trim();
  return presets.filter((preset) => {
    if (filters.brand !== ALL_BRANDS && preset.brand !== filters.brand) {
      return false;
    }
    if (filters.form !== null && preset.form_factor !== filters.form) {
      return false;
    }
    if (query.length === 0) return true;
    return matchesQuery(keys.get(preset.id) ?? searchKey(preset), query);
  });
}
