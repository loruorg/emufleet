"use client";

/**
 * Saved places: keep the device's position under a name, then send any
 * device back to it. The list is for every device.
 */

import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { useEffect, useId, useState } from "react";

import { Trash } from "@/components/icons";
import { Caption, Field, Rows, TextInput } from "@/components/inspector/kit";
import { formatPosition } from "@/components/inspector/state/location-format";
import { Note } from "@/components/inspector/state/shared";
import { Pill, RoundButton } from "@/components/phone/screen";
import { errorText } from "@/hooks/use-device-state";
import { MAX_PLACE_NAME_CHARS, type Place } from "@/types/geo";

/** The list as the backend last returned it, so a screen that opens again
 *  shows it at once. */
let known: Place[] | null = null;

export function Places({
  here,
  blocked,
  onApply,
  onSpeak,
  t,
}: {
  /** Where the device is now: what Save keeps. Null before the first fix. */
  here: { latitude: number; longitude: number; altitude: number | null } | null;
  /** Places cannot be sent now; the reason is on screen above. */
  blocked: boolean;
  /** Send the device to a place. Throws when the device refuses. */
  onApply: (place: Place) => Promise<void>;
  onSpeak: (spoken: string) => void;
  t: TFunction;
}) {
  const nameId = useId();
  const [places, setPlaces] = useState<Place[]>(() => known ?? []);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    invoke<Place[]>("list_places")
      .then((list) => {
        known = list;
        if (live) setPlaces(list);
      })
      .catch((failure: unknown) => {
        if (live) setError(errorText(failure));
      });
    return () => {
      live = false;
    };
  }, []);

  const change = async (call: () => Promise<Place[]>, spoken: string) => {
    setBusy(true);
    setError(null);
    try {
      const list = await call();
      known = list;
      setPlaces(list);
      onSpeak(spoken);
      return true;
    } catch (failure) {
      setError(errorText(failure));
      return false;
    } finally {
      setBusy(false);
    }
  };

  const trimmed = name.trim();
  const save = async () => {
    if (!here || trimmed.length === 0) return;
    const saved = await change(
      () =>
        invoke<Place[]>("save_place", {
          request: { name: trimmed, ...here },
        }),
      t("deviceState.location.placeSaved", { name: trimmed }),
    );
    if (saved) setName("");
  };

  const apply = async (place: Place) => {
    setBusy(true);
    setError(null);
    try {
      await onApply(place);
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  };

  const hint = !here
    ? t("deviceState.location.placeNeedsPin")
    : trimmed.length === 0
      ? t("deviceState.location.placeNeedsName", {
          position: formatPosition(here, t),
        })
      : t("deviceState.location.placeWillSave", {
          position: formatPosition(here, t),
        });

  return (
    <section className="flex flex-col gap-3">
      <Caption>{t("deviceState.location.places")}</Caption>

      <form
        className="flex flex-col gap-3"
        onSubmit={(event) => {
          event.preventDefault();
          void save();
        }}
      >
        <Field
          label={t("deviceState.location.placeName")}
          htmlFor={nameId}
          hint={hint}
        >
          <div className="flex gap-2">
            <TextInput
              id={nameId}
              value={name}
              maxLength={MAX_PLACE_NAME_CHARS}
              disabled={busy}
              placeholder={t("deviceState.location.placeNamePlaceholder")}
              onChange={(event) => setName(event.target.value)}
            />
            <Pill
              type="submit"
              className="h-11 shrink-0"
              disabled={busy || !here || trimmed.length === 0}
            >
              {t("deviceState.location.savePlace")}
            </Pill>
          </div>
        </Field>
      </form>

      {places.length > 0 ? (
        <Rows label={t("deviceState.location.places")}>
          {places.map((place) => (
            <div
              key={place.id}
              className="group-row flex min-h-12 items-center gap-3 px-4 py-2"
            >
              <span className="min-w-0 flex-1">
                <span className="text-ink block truncate text-base leading-5">
                  {place.name}
                </span>
                <span className="font-data text-muted block truncate text-xs">
                  {formatPosition(place, t)}
                </span>
              </span>
              <Pill
                size="sm"
                disabled={busy || blocked}
                onClick={() => void apply(place)}
                aria-label={t("deviceState.location.applyPlace", {
                  name: place.name,
                })}
              >
                {t("deviceState.common.apply")}
              </Pill>
              <RoundButton
                label={t("deviceState.location.deletePlace", {
                  name: place.name,
                })}
                disabled={busy}
                onClick={() =>
                  void change(
                    () => invoke<Place[]>("delete_place", { id: place.id }),
                    t("deviceState.location.placeDeleted", {
                      name: place.name,
                    }),
                  )
                }
                className="text-muted hover:text-ink -mr-2 size-11"
              >
                <Trash className="size-[18px]" />
              </RoundButton>
            </div>
          ))}
        </Rows>
      ) : (
        <Note>{t("deviceState.location.noPlaces")}</Note>
      )}

      {error ? <Note tone="error">{error}</Note> : null}
    </section>
  );
}
