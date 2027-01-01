"use client";

import { useSyncExternalStore } from "react";

import { type City, readCities } from "@/components/phones/map/city-search";

/** The cities load once, with the first screen that needs a place. */
let cities: City[] = [];
let isLoading = false;
const listeners = new Set<() => void>();
const NONE: City[] = [];

async function load() {
  const data = (await import("@/components/phones/map/data/cities.json"))
    .default;
  cities = readCities(data);
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  if (!isLoading) {
    isLoading = true;
    void load().catch((cause) => {
      isLoading = false;
      console.warn("The list of cities did not load", cause);
    });
  }
  return () => {
    listeners.delete(listener);
  };
}

/** The largest first. Empty until the list is here. */
export function useCities(): readonly City[] {
  return useSyncExternalStore(
    subscribe,
    () => cities,
    () => NONE,
  );
}
