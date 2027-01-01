"use client";

import { useDeferredValue, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import { Group, Screen, SelectMark } from "@/components/phone/screen";
import { attempt } from "@/components/phones/actions";
import { fold } from "@/components/phones/map/city-search";
import {
  countryName,
  localeName,
  ownLanguageName,
  zoneCity,
  zoneOffset,
} from "@/components/phones/names";
import { PhoneGuard } from "@/components/phones/phone-screen";
import { SearchField } from "@/components/phones/search-field";
import { useShell } from "@/components/shell/shell-context";
import {
  changePhone,
  setPhoneCountry,
  setPhoneRoute,
  usePhoneCountries,
} from "@/hooks/use-phones";
import type { Phone, PhoneCountry } from "@/types/phones";

export type ChooseWhat = "country" | "language" | "zone" | "operator";

interface Option {
  key: string;
  label: string;
  /** More words for the line and for the search. */
  note: string;
}

interface Choosing {
  value: string;
  /** The ones of the phone's country, which come first. */
  near: Option[];
  all: Option[];
  choose: (key: string) => Promise<void>;
}

/** One long list with a search, for a country, a language and the like. */
export function ChooseScreen({ id, what }: { id: string; what: ChooseWhat }) {
  return (
    <PhoneGuard id={id}>
      {(phone) => <List phone={phone} what={what} />}
    </PhoneGuard>
  );
}

const byLabel = (a: Option, b: Option) => a.label.localeCompare(b.label, "en");

function optionsFor(
  phone: Phone,
  what: ChooseWhat,
  countries: PhoneCountry[],
): Choosing {
  const home = countries.find((country) => country.code === phone.country);
  const { region, sim } = phone.device;
  switch (what) {
    case "country":
      return {
        value: phone.country,
        near: [],
        all: countries
          .map(({ code }) => ({
            key: code,
            label: countryName(code),
            note: "",
          }))
          .sort(byLabel),
        choose: async (key) => {
          await setPhoneCountry(phone.id, key);
          // A country that a person chose does not come from the connection.
          if (phone.followsRoute && phone.route.kind === "route")
            await setPhoneRoute(phone.id, phone.route, false);
        },
      };
    case "language": {
      const option = (locale: string): Option => ({
        key: locale,
        label: localeName(locale),
        note: ownLanguageName(locale),
      });
      const locales = new Set(countries.flatMap((country) => country.locales));
      return {
        value: region.locale,
        near: (home?.locales ?? []).map(option),
        all: [...locales].map(option).sort(byLabel),
        choose: (locale) => changePhone(phone.id, { region: { locale } }),
      };
    }
    case "zone": {
      const now = Date.now();
      const option = (zone: string): Option => ({
        key: zone,
        label: zoneCity(zone),
        note: `${zoneOffset(zone, now)}, ${zone.split("/")[0].replaceAll("_", " ")}`,
      });
      return {
        value: region.time_zone,
        near: (home?.timeZones ?? []).map(option),
        all: Intl.supportedValuesOf("timeZone").map(option).sort(byLabel),
        choose: (time_zone) => changePhone(phone.id, { region: { time_zone } }),
      };
    }
    case "operator":
      return {
        value: sim.operator,
        near: [],
        all: (home?.operators ?? []).map(({ code, name }) => ({
          key: code,
          label: name,
          note: code,
        })),
        choose: (operator) => changePhone(phone.id, { sim: { operator } }),
      };
  }
}

function List({ phone, what }: { phone: Phone; what: ChooseWhat }) {
  const { t } = useTranslation();
  const { pop } = useShell();
  const countries = usePhoneCountries();
  const [text, setText] = useState("");
  const [chosen, setChosen] = useState<string | null>(null);
  const query = fold(useDeferredValue(text));
  const { value, near, all, choose } = useMemo(
    () => optionsFor(phone, what, countries),
    [phone, what, countries],
  );
  const matches = (option: Option) =>
    fold(`${option.label} ${option.note} ${option.key}`).includes(query);
  const first = near.filter(matches);
  const rest = all.filter(
    (option) => matches(option) && !near.some(({ key }) => key === option.key),
  );
  const title = t(`phones.region.${what}`);

  const press = async (key: string) => {
    setChosen(key);
    const done = await attempt(phone.name, async () => {
      await choose(key);
      return true;
    });
    setChosen(null);
    if (done) pop();
  };
  const group = (options: Option[], name?: string) =>
    options.length > 0 ? (
      <Group title={name}>
        {options.map((option) => (
          <button
            key={option.key}
            type="button"
            data-pressable
            aria-current={option.key === (chosen ?? value) || undefined}
            disabled={chosen !== null}
            onClick={() => void press(option.key)}
            className="group-row flex min-h-12 w-full items-center gap-3 px-4 py-2 text-left"
          >
            <span className="min-w-0 flex-1">
              <span className="text-ink block text-base leading-5 break-words">
                {option.label}
              </span>
              {option.note && option.note !== option.label ? (
                <span className="text-muted block text-xs break-words">
                  {option.note}
                </span>
              ) : null}
            </span>
            {option.key === (chosen ?? value) ? <SelectMark on /> : null}
          </button>
        ))}
      </Group>
    ) : null;

  return (
    <Screen
      title={title}
      compact
      toolbar={
        all.length > 8 ? (
          <SearchField
            autoFocus
            value={text}
            onChange={setText}
            label={t("phones.search")}
          />
        ) : null
      }
    >
      <div className="pt-2">
        {group(first, near.length > 0 ? countryName(phone.country) : undefined)}
        {group(rest, near.length > 0 ? t("phones.region.all") : undefined)}
        {first.length + rest.length === 0 ? (
          <p role="status" className="text-muted px-5 pt-6 text-center text-sm">
            {t("phones.none", { text: text.trim() })}
          </p>
        ) : null}
      </div>
    </Screen>
  );
}
