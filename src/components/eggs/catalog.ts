import type { DessertId, EggId } from "@/types/eggs";

/** Every egg, in the order the list in Settings shows them. */
export const EGGS: readonly EggId[] = [
  "build",
  "konami",
  "gravity",
  "matrix",
  "lollipop",
  "kitkat",
  "marshmallow",
  "jellybean",
  "honeycomb",
  "pie",
  "oreo",
  "teapot",
];

/** A whole search query, lower case with single spaces, to its dessert. */
const DESSERTS: Record<string, DessertId> = {
  lollipop: "lollipop",
  kitkat: "kitkat",
  "kit kat": "kitkat",
  marshmallow: "marshmallow",
  jellybean: "jellybean",
  "jelly bean": "jellybean",
  honeycomb: "honeycomb",
  pie: "pie",
  oreo: "oreo",
};

export function normaliseQuery(value: string): string {
  return value.trim().toLowerCase().replace(/\s+/g, " ");
}

export function dessertFor(query: string): DessertId | null {
  return DESSERTS[normaliseQuery(query)] ?? null;
}
