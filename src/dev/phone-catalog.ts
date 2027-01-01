/**
 * Models and countries for the fake backend: enough of them to fill a list,
 * with the measures of a front for each shape that the real catalog has.
 */

import type { PhoneCountry, PhoneFront, PhoneModel } from "@/types/phones";

type Camera = NonNullable<PhoneFront["camera"]>;

/** A front from its size, the width of its frame and its corners. */
function front(
  width: number,
  height: number,
  edge: number,
  corner: number,
  camera: (Omit<Camera, "x"> & { x?: number }) | null,
): PhoneFront {
  return {
    width,
    height,
    corner,
    screen: {
      x: edge,
      y: edge,
      width: width - 2 * edge,
      height: height - 2 * edge,
      corner: Math.max(0.5, corner - edge),
    },
    camera: camera && { x: width / 2, ...camera },
  };
}

const hole = (y: number, size = 3.4, x?: number) => ({
  shape: "hole" as const,
  y,
  width: size,
  height: size,
  ...(x === undefined ? {} : { x }),
});
const drop = { shape: "drop" as const, y: 5.4, width: 5.4, height: 5 };
const pill = { shape: "pill" as const, y: 7.4, width: 13, height: 3.6 };

const model = (
  maker: string,
  name: string,
  year: number,
  diagonal: number,
  processor: string,
  shape: PhoneFront,
  kind: PhoneModel["kind"] = "phone",
): PhoneModel => ({
  id: `${maker}-${name}`.toLowerCase().replaceAll(/[^a-z0-9]+/g, "-"),
  maker,
  name,
  year,
  kind,
  front: shape,
  diagonal,
  processor,
  variants: [
    { ram: 8, storage: 128 },
    { ram: 12, storage: 256 },
  ],
  build: "UQ1A.240205.004",
  sources: [],
});

export const MODELS: PhoneModel[] = [
  model(
    "Google",
    "Pixel 8",
    2023,
    6.2,
    "Google Tensor G3",
    front(70.8, 150.5, 2.9, 10.5, hole(7)),
  ),
  model(
    "Google",
    "Pixel 8 Pro",
    2023,
    6.7,
    "Google Tensor G3",
    front(76.5, 162.6, 2.5, 10, hole(7)),
  ),
  model(
    "Google",
    "Pixel 7a",
    2023,
    6.1,
    "Google Tensor G2",
    front(72.9, 152, 4.2, 11, hole(8.4)),
  ),
  model(
    "Google",
    "Pixel Tablet",
    2023,
    10.95,
    "Google Tensor G2",
    front(169, 258, 9.5, 15, null),
    "tablet",
  ),
  model(
    "Samsung",
    "Galaxy S24",
    2024,
    6.2,
    "Exynos 2400",
    front(70.6, 147, 1.9, 9.5, hole(6.4, 3)),
  ),
  model(
    "Samsung",
    "Galaxy S24 Ultra",
    2024,
    6.8,
    "Snapdragon 8 Gen 3 for Galaxy",
    front(79, 162.3, 1.7, 2.6, hole(6.3, 3)),
  ),
  model(
    "Samsung",
    "Galaxy A15",
    2023,
    6.5,
    "MediaTek Helio G99",
    front(76.8, 160.1, 3.6, 8.5, drop),
  ),
  model(
    "Samsung",
    "Galaxy Z Fold5",
    2023,
    7.6,
    "Snapdragon 8 Gen 2 for Galaxy",
    front(129.9, 154.9, 3.4, 5, hole(8, 3, 97)),
    "foldable",
  ),
  model(
    "Xiaomi",
    "14",
    2023,
    6.36,
    "Snapdragon 8 Gen 3",
    front(71.5, 152.8, 1.9, 11, hole(6.6, 3)),
  ),
  model(
    "Xiaomi",
    "13T Pro",
    2023,
    6.67,
    "MediaTek Dimensity 9200+",
    front(76, 162.2, 2.3, 10, hole(6.8)),
  ),
  model(
    "Redmi",
    "Note 13 Pro",
    2024,
    6.67,
    "Snapdragon 7s Gen 2",
    front(74.2, 161.2, 2.3, 7, hole(6.6)),
  ),
  model(
    "OnePlus",
    "12",
    2024,
    6.82,
    "Snapdragon 8 Gen 3",
    front(75.8, 164.3, 2, 12, hole(6.8)),
  ),
  model(
    "Nothing",
    "Phone (2)",
    2023,
    6.7,
    "Snapdragon 8+ Gen 1",
    front(76.4, 162.1, 2.6, 13, hole(7)),
  ),
  model(
    "Motorola",
    "Edge 50 Pro",
    2024,
    6.7,
    "Snapdragon 7 Gen 3",
    front(72.4, 161.2, 2, 9, hole(6.8)),
  ),
  model(
    "Sony",
    "Xperia 1 V",
    2023,
    6.5,
    "Snapdragon 8 Gen 2",
    front(71, 165, 2.6, 6, null),
  ),
  model(
    "Honor",
    "Magic6 Pro",
    2024,
    6.8,
    "Snapdragon 8 Gen 3",
    front(75.8, 162.5, 1.8, 12, pill),
  ),
];

const country = (
  code: string,
  locales: string[],
  timeZones: string[],
  operators: [string, string][],
): PhoneCountry => ({
  code,
  locales,
  timeZones,
  operators: operators.map(([name, operator]) => ({ name, code: operator })),
});

export const COUNTRIES: PhoneCountry[] = [
  country(
    "DE",
    ["de-DE"],
    ["Europe/Berlin"],
    [
      ["Telekom.de", "26201"],
      ["Vodafone.de", "26202"],
      ["o2 - de", "26203"],
    ],
  ),
  country(
    "US",
    ["en-US", "es-US"],
    [
      "America/New_York",
      "America/Chicago",
      "America/Denver",
      "America/Los_Angeles",
    ],
    [
      ["T-Mobile", "310260"],
      ["Verizon", "311480"],
      ["AT&T", "310410"],
    ],
  ),
  country(
    "JP",
    ["ja-JP"],
    ["Asia/Tokyo"],
    [
      ["NTT DOCOMO", "44010"],
      ["SoftBank", "44020"],
      ["KDDI", "44051"],
    ],
  ),
  country(
    "GB",
    ["en-GB"],
    ["Europe/London"],
    [
      ["EE", "23430"],
      ["O2 - UK", "23410"],
    ],
  ),
  country(
    "FR",
    ["fr-FR"],
    ["Europe/Paris"],
    [
      ["Orange F", "20801"],
      ["SFR", "20810"],
    ],
  ),
  country(
    "BR",
    ["pt-BR"],
    ["America/Sao_Paulo", "America/Manaus"],
    [
      ["VIVO", "72406"],
      ["Claro BR", "72405"],
    ],
  ),
  country(
    "IN",
    ["en-IN", "hi-IN"],
    ["Asia/Kolkata"],
    [
      ["Jio 4G", "405857"],
      ["airtel", "40410"],
    ],
  ),
  country(
    "ES",
    ["es-ES", "ca-ES"],
    ["Europe/Madrid", "Atlantic/Canary"],
    [["Movistar", "21407"]],
  ),
  country("PL", ["pl-PL"], ["Europe/Warsaw"], [["Orange", "26003"]]),
  country(
    "AU",
    ["en-AU"],
    ["Australia/Sydney", "Australia/Perth"],
    [["Telstra", "50501"]],
  ),
  country(
    "CH",
    ["de-CH", "fr-CH", "it-CH"],
    ["Europe/Zurich"],
    [["Swisscom", "22801"]],
  ),
];

/** Where a phone stands in a new country. */
export const PLACES: Record<string, [number, number]> = {
  DE: [52.52, 13.405],
  US: [40.7128, -74.006],
  JP: [35.6812, 139.7671],
  GB: [51.5072, -0.1276],
  FR: [48.8566, 2.3522],
  BR: [-23.5505, -46.6333],
  IN: [19.076, 72.8777],
  ES: [40.4168, -3.7038],
  PL: [52.2297, 21.0122],
  AU: [-33.8688, 151.2093],
  CH: [47.3769, 8.5417],
};
