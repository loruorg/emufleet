import type { LatLon } from "@/components/phones/map/view";

/** A place with the words for it. It stays on this computer. */
export interface NamedPlace extends LatLon {
  name: string;
  /** Its region and country. */
  area: string;
}

const KEY = "emufleet.places";
const MOST = 6;

export function readRecentPlaces(): NamedPlace[] {
  try {
    const saved: unknown = JSON.parse(window.localStorage.getItem(KEY) ?? "[]");
    return Array.isArray(saved) ? saved.filter(isPlace) : [];
  } catch {
    return [];
  }
}

function isPlace(value: unknown): value is NamedPlace {
  if (typeof value !== "object" || value === null) return false;
  const place = value as Partial<NamedPlace>;
  return (
    typeof place.name === "string" &&
    typeof place.area === "string" &&
    Number.isFinite(place.latitude) &&
    Number.isFinite(place.longitude)
  );
}

/** The last one comes first. */
export function rememberPlace(place: NamedPlace): void {
  const others = readRecentPlaces().filter(
    (entry) => entry.name !== place.name || entry.area !== place.area,
  );
  try {
    window.localStorage.setItem(
      KEY,
      JSON.stringify([place, ...others].slice(0, MOST)),
    );
  } catch {
    // Without a store the list of this session stays empty.
  }
}
