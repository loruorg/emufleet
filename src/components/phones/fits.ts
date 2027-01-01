/**
 * Values that no longer fit the rest of the phone. Nothing is stopped: the
 * list says it next to the value, and the person decides.
 */

import type { Phone, PhoneCountry, PhoneModel } from "../../types/phones.ts";

export type Misfit =
  | { path: string; reason: "model"; model: string }
  | { path: string; reason: "check" }
  | { path: string; reason: "rate" }
  | { path: string; reason: "room" }
  | { path: string; reason: "country"; country: string };

/** The last digit of an IMEI is made from the others. */
export function hasCheckDigit(imei: string): boolean {
  if (!/^\d{15}$/.test(imei)) return false;
  const sum = [...imei].reduce((total, digit, index) => {
    const value = Number(digit) * (index % 2 === 1 ? 2 : 1);
    return total + (value > 9 ? value - 9 : value);
  }, 0);
  return sum % 10 === 0;
}

export function misfits(
  phone: Phone,
  model: PhoneModel | null,
  countries: readonly PhoneCountry[],
): Misfit[] {
  const { identity, build, screen, memory, sim, region } = phone.device;
  const found: Misfit[] = [];
  const own = `${identity.brand}/${identity.product}/${identity.device}:`;
  if (!build.fingerprint.startsWith(own))
    found.push({
      path: "build.fingerprint",
      reason: "model",
      model: identity.model,
    });
  if (
    model &&
    identity.manufacturer.toLowerCase() !== model.maker.toLowerCase() &&
    phone.changed.includes("identity.manufacturer")
  )
    found.push({
      path: "identity.manufacturer",
      reason: "model",
      model: model.name,
    });
  if (!screen.refresh_rates.includes(screen.refresh_rate))
    found.push({ path: "screen.refresh_rate", reason: "rate" });
  if (memory.available_bytes > memory.total_bytes)
    found.push({ path: "memory.available_bytes", reason: "room" });
  if (memory.storage_free_bytes > memory.storage_total_bytes)
    found.push({ path: "memory.storage_free_bytes", reason: "room" });
  if (!sim.imei.every(hasCheckDigit))
    found.push({ path: "sim.imei", reason: "check" });

  const country = countries.find((entry) => entry.code === phone.country);
  if (country) {
    const misses = (path: string) =>
      found.push({ path, reason: "country", country: country.code });
    if (!country.timeZones.includes(region.time_zone))
      misses("region.time_zone");
    if (
      sim.state !== "absent" &&
      !country.operators.some(({ code }) => code === sim.operator)
    )
      misses("sim.operator");
  }
  return found;
}
