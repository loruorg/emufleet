/**
 * Values that no longer fit the rest of the phone. Nothing is stopped: the
 * list says it next to the value, and the person decides. What cannot work at
 * all, such as a wrong check digit, the backend refuses.
 */

import type { Phone, PhoneCountry, PhoneModel } from "../../types/phones.ts";

export type Misfit =
  | { path: string; reason: "model"; model: string }
  | { path: string; reason: "country"; country: string };

export function misfits(
  phone: Phone,
  model: PhoneModel | null,
  countries: readonly PhoneCountry[],
): Misfit[] {
  const { identity, build, sim, region } = phone.device;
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
