"use client";

import { useMemo } from "react";
import { useTranslation } from "react-i18next";

import { useCities } from "@/components/phones/map/cities";
import { cityAt } from "@/components/phones/map/city-search";
import type { LatLon } from "@/components/phones/map/view";
import { countryAt, useWorld } from "@/components/phones/map/world";
import { countryName } from "@/components/phones/names";

interface Here {
  /** `Berlin, Germany`. Empty while the map loads. */
  name: string;
  /** ISO 3166-1. Null on the sea. */
  country: string | null;
}

/** What a point of the earth is called, and the country it is in. */
export function useHere({ latitude, longitude }: LatLon): Here {
  const { t } = useTranslation();
  const cities = useCities();
  const world = useWorld();
  return useMemo(() => {
    if (cities.length === 0 || !world) return { name: "", country: null };
    const at = { latitude, longitude };
    const found = cityAt(cities, at);
    // A coast is drawn with few points, so a harbor can be outside of it.
    const country =
      countryAt(world, at) ??
      (found && !found.isNear ? found.city.country : null);
    if (!country) return { name: t("phones.place.sea"), country: null };
    if (!found || found.city.country !== country)
      return { name: countryName(country), country };
    return {
      name: t(found.isNear ? "phones.place.near" : "phones.place.in", {
        city: found.city.name,
        country: countryName(country),
      }),
      country,
    };
  }, [cities, world, latitude, longitude, t]);
}

export function usePlaceName(at: LatLon): string {
  return useHere(at).name;
}
