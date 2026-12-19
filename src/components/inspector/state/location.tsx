"use client";

/**
 * GPS location: the plot, a position set by hand, saved places and route
 * playback.
 *
 * # Latitude and longitude
 *
 * `geo fix` takes longitude first. That reversal happens once, in Rust. Every
 * field, label and axis here says which is which in words, because a silently
 * swapped pair puts London in the Southern Ocean and reports success.
 */

import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { useCallback, useId, useState } from "react";

import {
  Actions,
  Caption,
  Fact,
  Field,
  Rows,
  TextInput,
} from "@/components/inspector/kit";
import {
  formatLatitude,
  formatLongitude,
  formatPosition,
} from "@/components/inspector/state/location-format";
import {
  type LatLon,
  markerMotion,
  readFix,
} from "@/components/inspector/state/location-geometry";
import { Places } from "@/components/inspector/state/location-places";
import { type Marker, Plot } from "@/components/inspector/state/location-plot";
import { RouteBlock } from "@/components/inspector/state/location-route";
import { Live, Note, SectionState } from "@/components/inspector/state/shared";
import { Pill } from "@/components/phone/screen";
import type { RouteTrace } from "@/hooks/route-trace";
import {
  errorText,
  isReachable,
  locationChannel,
  useLocation,
  useRoutePlayback,
} from "@/hooks/use-device-state";
import { NO_VALUE } from "@/lib/format";
import type { Device } from "@/types/device";
import type { LastFix } from "@/types/geo";

/** A position to send, with the altitude when there is one. */
interface Position extends LatLon {
  altitude: number | null;
}

/* -------------------------------------------------------------------------
 * Section
 * ---------------------------------------------------------------------- */

/** `12 of 120` while a route plays, else the last fix to two places. */
export function LocationSummary({
  device,
  t,
}: {
  device: Device;
  t: TFunction;
}) {
  const fix = useLocation(device);
  const playback = useRoutePlayback(device);
  const route = playback.status.value;

  if (route && route.state === "playing") {
    return (
      <span>
        {t("deviceState.location.of", {
          done: route.index,
          total: route.total,
        })}
      </span>
    );
  }
  const at = fix.value?.fix;
  if (!at || !Number.isFinite(at.latitude) || !Number.isFinite(at.longitude))
    return <span>{NO_VALUE}</span>;
  return (
    <span>
      {at.latitude.toFixed(2)}, {at.longitude.toFixed(2)}
    </span>
  );
}

/**
 * Where the marker is: the newest of the route's last delivered fix and the
 * last fix sent by any other path (by hand, from the plot or a saved place).
 */
function markerFor(trace: RouteTrace, last: LastFix | null): Marker | null {
  const tick = trace.last;
  const routeIsNewer =
    tick !== null &&
    (last === null ||
      last.source === "route" ||
      Date.parse(last.sentAt) <= trace.lastAt);
  if (tick && routeIsNewer) {
    return {
      at: { latitude: tick.latitude, longitude: tick.longitude },
      bearing: tick.bearingDegrees,
      pingKey: null,
      motion: markerMotion(trace.points.at(-1) ?? null, tick.speedMultiplier),
    };
  }
  if (!last) return null;
  return {
    at: { latitude: last.fix.latitude, longitude: last.fix.longitude },
    bearing: null,
    pingKey: last.source === "manual" ? last.sentAt : null,
    motion: {},
  };
}

export function LocationBody({ device, t }: { device: Device; t: TFunction }) {
  const fix = useLocation(device);
  const playback = useRoutePlayback(device);
  const reachable = isReachable(device);
  const [announcement, setAnnouncement] = useState<string | null>(null);
  const [pickError, setPickError] = useState<string | null>(null);
  // Bumped when the plot or a saved place sets the position, so the fields
  // show it.
  const [seed, setSeed] = useState<{ key: number; at: Position } | null>(null);

  const route = playback.status.value;
  const playing = route?.state === "playing";
  const last = fix.value ?? null;
  const marker = markerFor(playback.trace, last);
  // A marker with a heading is a route tick; a remembered route fix has none.
  const ticked = marker !== null && marker.bearing !== null;
  const fromRoute = ticked || last?.source === "route";

  // Why no position can be sent now. It shows under the position fields and
  // covers the plot and the saved places too.
  const blocked = !reachable
    ? t("deviceState.location.needsDevice", { name: device.display_name })
    : playing
      ? t("deviceState.location.playingBlocks")
      : null;

  const send = useCallback(
    async (at: Position) => {
      const next = await invoke<LastFix>("set_location", {
        request: { deviceId: device.id, ...at },
      });
      locationChannel.put(device.id, next);
      setAnnouncement(
        t("deviceState.common.announce", {
          label: t("deviceState.location.title"),
          value: formatPosition(at, t),
        }),
      );
    },
    [device.id, t],
  );

  const sendAndShow = useCallback(
    async (at: Position) => {
      await send(at);
      setSeed((previous) => ({ key: (previous?.key ?? 0) + 1, at }));
    },
    [send],
  );

  const pick = useCallback(
    (at: LatLon) => {
      setPickError(null);
      sendAndShow({ ...at, altitude: null }).catch((failure: unknown) =>
        setPickError(errorText(failure)),
      );
    },
    [sendAndShow],
  );

  const fields: Position | null =
    seed?.at ??
    (last
      ? {
          latitude: last.fix.latitude,
          longitude: last.fix.longitude,
          altitude: last.fix.altitude,
        }
      : null);

  return (
    <SectionState
      phase={fix.phase}
      error={fix.error}
      // Opening a route and the saved places work on a stopped device, so the
      // body always shows. Each control that needs a running device says so
      // beside it.
      hasValue
      idleMessage={t("deviceState.common.notRunning", {
        name: device.display_name,
      })}
      loadingMessage={t("deviceState.common.loading")}
      emptyMessage={t("deviceState.location.neverSet")}
      retryLabel={t("deviceState.common.retry")}
      onRetry={() => void locationChannel.refresh(device.id)}
    >
      <Live message={announcement} />

      <Plot
        route={route}
        preview={playback.preview}
        trace={playback.trace}
        marker={marker}
        onPick={blocked ? null : pick}
        t={t}
      />
      {pickError ? <Note tone="error">{pickError}</Note> : null}

      {marker ? (
        <Rows>
          <Fact
            label={t("deviceState.location.latitude")}
            value={formatLatitude(marker.at.latitude, t)}
          />
          <Fact
            label={t("deviceState.location.longitude")}
            value={formatLongitude(marker.at.longitude, t)}
          />
          <Fact
            label={t("deviceState.location.source")}
            value={
              fromRoute
                ? t("deviceState.location.fromRoute")
                : t("deviceState.location.manual")
            }
          />
        </Rows>
      ) : (
        <Note>{t("deviceState.location.neverSet")}</Note>
      )}

      <Manual
        // A new start for the fields when the position is set from elsewhere,
        // and when the first fix arrives after the section opened.
        key={seed ? `seed-${seed.key}` : last ? "fix" : "none"}
        initial={fields}
        blocked={blocked}
        onSend={send}
        t={t}
      />

      <Places
        here={
          marker
            ? {
                ...marker.at,
                altitude:
                  (ticked
                    ? playback.trace.last?.altitude
                    : last?.fix.altitude) ?? null,
              }
            : null
        }
        blocked={blocked !== null}
        onApply={(place) =>
          sendAndShow({
            latitude: place.latitude,
            longitude: place.longitude,
            altitude: place.altitude,
          })
        }
        onSpeak={setAnnouncement}
        t={t}
      />

      <RouteBlock
        device={device}
        playback={playback}
        reachable={reachable}
        t={t}
        onSpeak={(spoken) =>
          setAnnouncement(
            t("deviceState.common.announce", {
              label: t("deviceState.location.route"),
              value: spoken,
            }),
          )
        }
      />
    </SectionState>
  );
}

/* -------------------------------------------------------------------------
 * Setting a position by hand
 * ---------------------------------------------------------------------- */

function Manual({
  initial,
  blocked,
  onSend,
  t,
}: {
  /** What the fields start with: the device's position, when it has one. */
  initial: Position | null;
  /** Why a position cannot be sent now, or null. */
  blocked: string | null;
  onSend: (at: Position) => Promise<void>;
  t: TFunction;
}) {
  const latId = useId();
  const lonId = useId();
  const altId = useId();
  const [latitude, setLatitude] = useState(() =>
    initial ? String(initial.latitude) : "51.5072",
  );
  const [longitude, setLongitude] = useState(() =>
    initial ? String(initial.longitude) : "-0.1276",
  );
  const [altitude, setAltitude] = useState(() =>
    initial?.altitude !== null && initial?.altitude !== undefined
      ? String(initial.altitude)
      : "",
  );
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const entry = readFix(latitude, longitude, altitude);
  const disabled = blocked !== null;

  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!entry.ok || disabled) return;
    setError(null);
    setBusy(true);
    try {
      await onSend({
        latitude: entry.latitude,
        longitude: entry.longitude,
        altitude: entry.altitude,
      });
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  };

  // One line under the fields: why nothing can be sent, what is wrong with
  // the entry, or how to fill it in.
  const reason = blocked
    ? blocked
    : !entry.ok
      ? t(`deviceState.location.problem.${entry.problem}`)
      : null;

  return (
    <form onSubmit={submit} className="flex flex-col gap-3">
      <Caption>{t("deviceState.location.manualTitle")}</Caption>
      {/* Three equal columns on one grid, so the labels and the fields sit on
          the same two lines whatever the copy length. */}
      <div className="grid grid-cols-3 items-start gap-2 [&>*]:min-w-0">
        <Field label={t("deviceState.location.latitudeShort")} htmlFor={latId}>
          <TextInput
            id={latId}
            data
            value={latitude}
            disabled={disabled}
            inputMode="decimal"
            aria-invalid={
              !entry.ok && entry.problem.startsWith("latitude")
                ? true
                : undefined
            }
            onChange={(event) => setLatitude(event.target.value)}
            aria-label={t("deviceState.location.latitude")}
            className="px-2.5"
          />
        </Field>
        <Field label={t("deviceState.location.longitudeShort")} htmlFor={lonId}>
          <TextInput
            id={lonId}
            data
            value={longitude}
            disabled={disabled}
            inputMode="decimal"
            aria-invalid={
              !entry.ok && entry.problem.startsWith("longitude")
                ? true
                : undefined
            }
            onChange={(event) => setLongitude(event.target.value)}
            aria-label={t("deviceState.location.longitude")}
            className="px-2.5"
          />
        </Field>
        <Field label={t("deviceState.location.altitude")} htmlFor={altId}>
          <TextInput
            id={altId}
            data
            value={altitude}
            disabled={disabled}
            inputMode="decimal"
            aria-invalid={
              !entry.ok && entry.problem === "altitudeInvalid"
                ? true
                : undefined
            }
            onChange={(event) => setAltitude(event.target.value)}
            aria-label={t("deviceState.location.altitude")}
            placeholder={t("deviceState.location.altitudeOptional")}
            className="px-2.5"
          />
        </Field>
      </div>

      {error ? (
        <Note tone="error">{error}</Note>
      ) : (
        <Note>{reason ?? t("deviceState.location.manualHelp")}</Note>
      )}

      <Actions fill>
        <Pill
          type="submit"
          tone="solid"
          className="h-11"
          disabled={disabled || busy || !entry.ok}
        >
          {busy
            ? t("deviceState.common.applying")
            : t("deviceState.location.setPosition")}
        </Pill>
      </Actions>
    </form>
  );
}
