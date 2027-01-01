import type { LatLon } from "@/components/phones/map/view";

/**
 * A position that somebody pasted: `52.52, 13.405`, `52°31'12"N 13°24'18"E`, or
 * the link of a map. Null when it is a name.
 */
export function readCoordinates(text: string): LatLon | null {
  return fromLink(text) ?? fromDegrees(text) ?? fromNumbers(text);
}

const NUMBER = String.raw`[-+]?\d{1,3}(?:\.\d+)?`;

function valid(latitude: number, longitude: number): LatLon | null {
  return Math.abs(latitude) <= 90 && Math.abs(longitude) <= 180
    ? { latitude, longitude }
    : null;
}

function fromNumbers(text: string): LatLon | null {
  const found = new RegExp(
    String.raw`^\s*\(?\s*(${NUMBER})\s*[,;\s]\s*(${NUMBER})\s*\)?\s*$`,
  ).exec(text.replace(/(\d),(\d)/g, commaOf(text)));
  return found ? valid(Number(found[1]), Number(found[2])) : null;
}

/** `52,52 13,40` has decimal commas. `52,13` has one that parts two numbers. */
function commaOf(text: string): string {
  const commas = text.match(/\d,\d/g)?.length ?? 0;
  return commas >= 2 && !text.includes(".") ? "$1.$2" : "$1, $2";
}

const PART = String.raw`(\d{1,3}(?:\.\d+)?)\s*°\s*(?:(\d{1,2}(?:\.\d+)?)\s*['′]\s*)?(?:(\d{1,2}(?:\.\d+)?)\s*(?:["″]|'')\s*)?`;

function fromDegrees(text: string): LatLon | null {
  const found = new RegExp(
    String.raw`^\s*${PART}([NS])[\s,;]*${PART}([EW])\s*$`,
    "i",
  ).exec(text);
  if (!found) return null;
  const degrees = (at: number) =>
    Number(found[at]) +
    Number(found[at + 1] ?? 0) / 60 +
    Number(found[at + 2] ?? 0) / 3600;
  return valid(
    /s/i.test(found[4]) ? -degrees(1) : degrees(1),
    /w/i.test(found[8]) ? -degrees(5) : degrees(5),
  );
}

/** The point comes first in `!3d52.5!4d13.4`, then the middle of the map. */
const LINKS = [
  `!3d(${NUMBER})!4d(${NUMBER})`,
  String.raw`[?&](?:q|ll|query|destination|sll)=(?:loc:)?(${NUMBER})(?:,|%2C)\+?(${NUMBER})`,
  `[?&]mlat=(${NUMBER})&mlon=(${NUMBER})`,
  String.raw`#map=[\d.]+/(${NUMBER})/(${NUMBER})`,
  `@(${NUMBER}),(${NUMBER})`,
  `^geo:(${NUMBER}),(${NUMBER})`,
];

function fromLink(text: string): LatLon | null {
  if (!/^\s*(https?:|geo:)/i.test(text)) return null;
  for (const link of LINKS) {
    const found = new RegExp(link).exec(text.trim());
    if (found) return valid(Number(found[1]), Number(found[2]));
  }
  return null;
}

/** As everywhere on the web: latitude first, five digits are one meter. */
export function writeCoordinates({ latitude, longitude }: LatLon): string {
  return `${latitude.toFixed(5)}, ${longitude.toFixed(5)}`;
}
