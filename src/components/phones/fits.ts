/**
 * Values that do not fit the rest of the phone and still work: the list says it
 * next to the value, and the person decides. What no app could start with, such
 * as a wrong check digit or a fingerprint of another model, the backend refuses.
 */

import type { Phone, PhoneCountry, PhoneModel } from "../../types/phones.ts";

type Misfit =
  | { path: string; reason: "model"; model: string }
  | { path: string; reason: "country"; country: string };

export function misfits(
  phone: Phone,
  model: PhoneModel | null,
  countries: readonly PhoneCountry[],
): Misfit[] {
  const { identity, sim, region } = phone.device;
  const found: Misfit[] = [];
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
