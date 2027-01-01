"use client";

import type { Phone, PhoneModel } from "@/types/phones";

/** Names of countries, languages and time zones in the words of the app. */

const REGIONS = new Intl.DisplayNames("en", { type: "region" });
const LANGUAGES = new Intl.DisplayNames("en", {
  type: "language",
  languageDisplay: "standard",
});

/** The code itself when it is not one. */
export function countryName(code: string): string {
  try {
    return REGIONS.of(code) ?? code;
  } catch {
    return code;
  }
}

/** `de-DE` as `German (Germany)`. */
export function localeName(locale: string): string {
  try {
    return LANGUAGES.of(locale) ?? locale;
  } catch {
    return locale;
  }
}

/** `de-DE` as `German`. */
export function languageName(locale: string): string {
  return localeName(locale.split("-")[0]);
}

/** The language in its own words, for people who look for theirs. */
export function ownLanguageName(locale: string): string {
  try {
    const own = new Intl.DisplayNames(locale, { type: "language" });
    return own.of(locale.split("-")[0]) ?? locale;
  } catch {
    return locale;
  }
}

/** `America/Argentina/Buenos_Aires` as `Buenos Aires`. */
export function zoneCity(zone: string): string {
  return (zone.split("/").at(-1) ?? zone).replaceAll("_", " ");
}

/** `GMT+9`, as it is on the day of `now`. */
export function zoneOffset(zone: string, now: number): string {
  try {
    return (
      new Intl.DateTimeFormat("en", {
        timeZone: zone,
        timeZoneName: "shortOffset",
      })
        .formatToParts(now)
        .find((part) => part.type === "timeZoneName")?.value ?? ""
    );
  } catch {
    return "";
  }
}

/** What the clock of the phone shows. */
export function phoneClock(phone: Phone, now: number): string {
  const { region, clock } = phone.device;
  try {
    return new Intl.DateTimeFormat("en-US", {
      timeZone: region.time_zone,
      hour: region.is_24_hour ? "2-digit" : "numeric",
      minute: "2-digit",
      hourCycle: region.is_24_hour ? "h23" : "h12",
    }).format(now + clock.offset_ms);
  } catch {
    return "";
  }
}

/** `Google Pixel 8`. A maker whose name begins the model is not said twice. */
export function modelName(model: PhoneModel | null, phone?: Phone): string {
  if (model)
    return model.name.toLowerCase().startsWith(model.maker.toLowerCase())
      ? model.name
      : `${model.maker} ${model.name}`;
  return phone ? phone.device.identity.model : "";
}

/**
 * What stands under the name of a phone: the model, or what the name does not
 * say of it. Empty when the name is that of the model.
 */
export function modelLine(model: PhoneModel | null, phone: Phone): string {
  const full = modelName(model, phone);
  if (phone.name === full) return "";
  return phone.name === model?.name ? model.maker : full;
}
