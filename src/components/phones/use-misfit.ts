"use client";

import { useMemo } from "react";
import { useTranslation } from "react-i18next";

import { misfits } from "@/components/phones/fits";
import { countryName } from "@/components/phones/names";
import { usePhoneCountries, usePhoneModel } from "@/hooks/use-phones";
import type { Phone } from "@/types/phones";

/** One quiet sentence for a value that does not fit the rest, or null. */
export function useMisfit(
  phone: Phone,
  path: readonly string[],
): string | null {
  const { t } = useTranslation();
  const model = usePhoneModel(phone.modelId);
  const countries = usePhoneCountries();
  const all = useMemo(
    () => misfits(phone, model, countries),
    [phone, model, countries],
  );
  const found = all.find((entry) => entry.path === path.join("."));
  if (!found) return null;
  switch (found.reason) {
    case "model":
      return t("phones.values.misfit.model", { model: found.model });
    case "country":
      return t("phones.values.misfit.country", {
        country: countryName(found.country),
      });
    default:
      return t(`phones.values.misfit.${found.reason}`);
  }
}
