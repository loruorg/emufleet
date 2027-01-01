"use client";

import {
  type KeyboardEvent,
  useDeferredValue,
  useId,
  useMemo,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";

import { Location } from "@/components/icons";
import { useCities } from "@/components/phones/map/cities";
import { findCities } from "@/components/phones/map/city-search";
import { readCoordinates } from "@/components/phones/map/coordinates";
import type { LatLon } from "@/components/phones/map/view";
import { countryName } from "@/components/phones/names";
import {
  type NamedPlace,
  readRecentPlaces,
  rememberPlace,
} from "@/components/phones/recent-places";
import { SearchField } from "@/components/phones/search-field";
import { cn } from "@/lib/utils";

/**
 * A city, a position or the link of a map. The list covers the map while the
 * field has the focus, and begins with the places that were chosen before.
 */
export function PlaceSearch({ onPick }: { onPick: (at: LatLon) => void }) {
  const { t } = useTranslation();
  const id = useId();
  const box = useRef<HTMLDivElement>(null);
  const cities = useCities();
  const [text, setText] = useState("");
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const [recent, setRecent] = useState<NamedPlace[]>([]);
  const query = useDeferredValue(text);

  const found = useMemo<NamedPlace[]>(() => {
    if (query.trim() === "") return recent;
    const at = readCoordinates(query);
    if (at) return [{ ...at, name: t("phones.place.position"), area: "" }];
    return findCities(cities, query, countryName).map((city) => ({
      latitude: city.latitude,
      longitude: city.longitude,
      name: city.name,
      area: [city.region, countryName(city.country)]
        .filter((part) => part && part !== city.name)
        .join(", "),
    }));
  }, [query, recent, cities, t]);

  const shown = Math.min(active, Math.max(0, found.length - 1));
  const listed = open && (found.length > 0 || query.trim() !== "");

  const pick = (place: NamedPlace | undefined) => {
    if (!place) return;
    if (place.area) rememberPlace(place);
    setText("");
    setOpen(false);
    (document.activeElement as HTMLElement | null)?.blur();
    onPick(place);
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      setOpen(true);
      const step = event.key === "ArrowDown" ? 1 : -1;
      setActive((shown + step + found.length) % Math.max(1, found.length));
    } else if (event.key === "Enter") {
      event.preventDefault();
      pick(found[shown]);
    } else if (event.key === "Escape" && open) {
      event.preventDefault();
      setOpen(false);
    }
  };

  return (
    <div ref={box} className="relative">
      <SearchField
        value={text}
        onChange={(next) => {
          setText(next);
          setActive(0);
          setOpen(true);
        }}
        label={t("phones.place.search")}
        role="combobox"
        aria-expanded={listed}
        aria-controls={`${id}list`}
        aria-autocomplete="list"
        aria-activedescendant={
          listed && found.length > 0 ? `${id}${shown}` : undefined
        }
        onFocus={() => {
          setRecent(readRecentPlaces());
          setOpen(true);
        }}
        onBlur={(event) => {
          if (!box.current?.contains(event.relatedTarget)) setOpen(false);
        }}
        onKeyDown={onKeyDown}
      />
      {listed ? (
        <div className="bg-float lip cast absolute inset-x-0 top-[3.5rem] z-20 max-h-[22rem] overflow-y-auto rounded-lg p-1.5">
          <div
            id={`${id}list`}
            role="listbox"
            aria-label={t("phones.place.found")}
          >
            {found.map((place, index) => (
              <button
                type="button"
                tabIndex={-1}
                key={`${place.name}${place.latitude},${place.longitude}`}
                id={`${id}${index}`}
                role="option"
                aria-selected={index === shown}
                // The field keeps the focus, so the list does not close first.
                onPointerDown={(event) => event.preventDefault()}
                onPointerEnter={() => setActive(index)}
                onClick={() => pick(place)}
                className={cn(
                  "flex min-h-11 w-full cursor-pointer items-center text-left gap-3 rounded-md px-3 py-2",
                  index === shown && "bg-[var(--map-active)]",
                )}
              >
                <Location className="text-muted size-5 shrink-0" />
                <span className="min-w-0">
                  <span className="text-ink block text-base leading-5 break-words">
                    {place.name}
                  </span>
                  <span className="text-muted block text-xs break-words">
                    {place.area || query.trim()}
                  </span>
                </span>
              </button>
            ))}
          </div>
          {found.length === 0 ? (
            <p role="status" className="text-muted px-3 py-2.5 text-sm">
              {t("phones.place.none", { text: query.trim() })}
            </p>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
