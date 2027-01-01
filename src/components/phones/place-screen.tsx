"use client";

import { open } from "@tauri-apps/plugin-dialog";
import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import { Choice, Toggle } from "@/components/phone/controls";
import { useLayer } from "@/components/phone/layer";
import { Group, Pill, Row, Screen } from "@/components/phone/screen";
import { attempt, change } from "@/components/phones/actions";
import { writeCoordinates } from "@/components/phones/map/coordinates";
import { PlaceMap } from "@/components/phones/map/place-map";
import { useHere } from "@/components/phones/map/use-place-name";
import type { LatLon } from "@/components/phones/map/view";
import {
  MovementBar,
  PACES,
  type Pace,
  WayBar,
} from "@/components/phones/movement";
import { countryName } from "@/components/phones/names";
import { PhoneGuard } from "@/components/phones/phone-screen";
import { PlaceSearch } from "@/components/phones/place-search";
import { ReopenLine } from "@/components/phones/reopen-line";
import { PHONE_SCREENS } from "@/components/phones/screens";
import { CopyButton } from "@/components/settings/primitives";
import { useShell } from "@/components/shell/shell-context";
import {
  changePhone,
  readTrack,
  setPhoneCountry,
  startMovement,
  steerMovement,
  usePhoneCountries,
} from "@/hooks/use-phones";
import { useFileDropClaim } from "@/lib/file-drop-claim";
import { isListed, type Phone, type PhoneTrack } from "@/types/phones";

const TRACK_FILES = ["gpx", "kml", "kmz"];
/** Meters. */
const ACCURACIES = ["5", "20", "100", "1000"] as const;

export function PlaceScreen({ id }: { id: string }) {
  return <PhoneGuard id={id}>{(phone) => <Place phone={phone} />}</PhoneGuard>;
}

function Place({ phone }: { phone: Phone }) {
  const { t } = useTranslation();
  const { push, stack } = useShell();
  const { depth } = useLayer();
  const { place } = phone.device;
  const { movement } = phone;
  const here = useHere(place);
  const track = useTrack(phone);
  const [jump, setJump] = useState(0);
  const [overview, setOverview] = useState(0);
  /** A press on the map now says where it goes. */
  const [pace, setPace] = useState<Pace | null>(null);

  const put = (at: LatLon) =>
    void attempt(phone.name, async () => {
      if (movement)
        await steerMovement({ id: phone.id, action: "stop", speed: null });
      await changePhone(phone.id, {
        place: { latitude: at.latitude, longitude: at.longitude },
      });
    });

  const go = useCallback(
    async (next: PhoneTrack) => {
      const done = await attempt(phone.name, async () => {
        await startMovement({
          id: phone.id,
          track: next,
          speed: 1,
          repeat: false,
        });
        return true;
      });
      if (done) window.setTimeout(() => setOverview((value) => value + 1), 60);
    },
    [phone.id, phone.name],
  );

  const onPick = (at: LatLon) => {
    if (!pace) return put(at);
    setPace(null);
    void go({
      kind: "points",
      points: [
        [place.latitude, place.longitude],
        [at.latitude, at.longitude],
      ],
      meters_per_second: PACES[pace],
    });
  };

  const isTrack = (path: string) =>
    TRACK_FILES.some((ending) => path.toLowerCase().endsWith(`.${ending}`));
  useFileDropClaim(stack.length === depth, {
    onOver: () => {},
    onDrop: (paths) => {
      const file = paths.find(isTrack);
      if (file) void go({ kind: "file", file });
    },
  });

  const chooseTrack = () =>
    attempt(phone.name, async () => {
      const file = await open({
        title: t("phones.place.trackTitle"),
        multiple: false,
        directory: false,
        filters: [
          { name: t("phones.place.trackFiles"), extensions: TRACK_FILES },
        ],
      });
      if (typeof file === "string") await go({ kind: "file", file });
    });

  const coordinates = writeCoordinates(place);

  return (
    <Screen
      title={t("phones.place.title")}
      compact
      toolbar={
        <PlaceSearch
          onPick={(at) => {
            put(at);
            setJump((value) => value + 1);
          }}
        />
      }
    >
      <div className="px-4 pb-4">
        <PlaceMap
          place={place}
          name={here.name}
          bearing={movement?.state === "playing" ? place.bearing : null}
          track={track}
          isPlanned={false}
          jump={jump}
          overview={overview}
          onPick={onPick}
        />
      </div>

      <div className="flex items-start gap-2 pr-4 pb-4 pl-7">
        <div className="min-w-0 flex-1">
          <p
            aria-live={movement ? "off" : "polite"}
            className="text-ink min-h-5 text-base leading-5 font-medium break-words"
          >
            {here.name}
          </p>
          <p className="font-data text-muted mt-1 text-xs select-text">
            {coordinates}
          </p>
          {isListed(phone.unseen, "place") ? (
            <p className="text-muted mt-1 text-xs">{t("phones.unseen")}</p>
          ) : null}
        </div>
        <CopyButton value={coordinates} label={t("phones.place.copy")} />
      </div>

      <CountryOffer phone={phone} country={here.country} />

      {movement ? (
        <MovementBar
          phone={phone}
          movement={movement}
          onOverview={() => setOverview((value) => value + 1)}
        />
      ) : pace ? (
        <WayBar pace={pace} onPace={setPace} onCancel={() => setPace(null)} />
      ) : (
        <Group>
          <Row
            label={t("phones.place.go")}
            description={t("phones.place.goNote")}
            onPress={() => setPace("walk")}
          />
          <Row
            label={t("phones.place.track")}
            description={t("phones.place.trackNote")}
            onPress={() => void chooseTrack()}
          />
        </Group>
      )}

      <Group>
        <Toggle
          label={t("phones.place.on")}
          checked={place.is_on}
          onChange={(is_on) => change(phone, { place: { is_on } })}
        />
        <Choice
          label={t("phones.place.accuracy")}
          value={String(place.accuracy)}
          missing={t("phones.place.meters", { count: place.accuracy })}
          choices={ACCURACIES.map((meters) => ({
            key: meters,
            label: t("phones.place.meters", { count: Number(meters) }),
          }))}
          onChange={(meters) =>
            change(phone, { place: { accuracy: Number(meters) } })
          }
        />
        <Row
          label={t("phones.place.more")}
          onPress={() =>
            push(PHONE_SCREENS.group, { id: phone.id, group: "place" })
          }
        />
      </Group>
      <ReopenLine phone={phone} />
    </Screen>
  );
}

/** The line of a movement. It is read once for each track. */
function useTrack(phone: Phone): LatLon[] {
  const [points, setPoints] = useState<[number, number][]>([]);
  const { movement } = phone;
  const key = movement
    ? `${movement.file ?? ""}|${movement.total}|${movement.distance}`
    : null;
  useEffect(() => {
    if (key === null) {
      setPoints([]);
      return;
    }
    let live = true;
    void readTrack(phone.id).then(
      (read) => live && setPoints(read),
      () => live && setPoints([]),
    );
    return () => {
      live = false;
    };
  }, [key, phone.id]);
  return useMemo(
    () => points.map(([latitude, longitude]) => ({ latitude, longitude })),
    [points],
  );
}

/** The pin is in another country than the rest of the phone. */
function CountryOffer({
  phone,
  country,
}: {
  phone: Phone;
  country: string | null;
}) {
  const { t } = useTranslation();
  const countries = usePhoneCountries();
  const [busy, setBusy] = useState(false);
  if (
    !country ||
    country === phone.country ||
    phone.movement ||
    !countries.some((entry) => entry.code === country)
  )
    return null;

  const use = async () => {
    setBusy(true);
    await attempt(phone.name, () =>
      setPhoneCountry(phone.id, country, { keepsPlace: true }),
    );
    setBusy(false);
  };
  return (
    <div className="px-4 pb-6">
      <div
        role="status"
        className="inset-group flex items-center gap-3 py-2.5 pr-2.5 pl-4"
      >
        <span className="text-ink min-w-0 flex-1 text-sm text-pretty">
          {t("phones.place.offer", { country: countryName(phone.country) })}
        </span>
        <Pill size="sm" disabled={busy} onClick={() => void use()}>
          {t("phones.place.take", { country: countryName(country) })}
        </Pill>
      </div>
    </div>
  );
}
