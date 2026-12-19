"use client";

/**
 * The route controls: open a GPX, KML or KMZ file, play, pause, stop, move to
 * a point of the route, speed and looping.
 *
 * Opening, speed, looping and unloading need no console, so they work on a
 * stopped device. Play and seek send fixes, so they need a running one, and
 * say so when they cannot.
 */

import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import type { TFunction } from "i18next";
import { useCallback, useState } from "react";

import { Play, Stop } from "@/components/icons";
import {
  Actions,
  Caption,
  Fact,
  Range,
  RowPicker,
  Rows,
} from "@/components/inspector/kit";
import { formatDistance } from "@/components/inspector/state/location-format";
import { Note, Working } from "@/components/inspector/state/shared";
import { Pill, RoundButton, Row, Switch } from "@/components/phone/screen";
import { errorText, type RoutePlayback } from "@/hooks/use-device-state";
import { formatElapsed } from "@/lib/format";
import type { Device } from "@/types/device";
import {
  ROUTE_FILE_EXTENSIONS,
  type RouteStatus,
  SAMPLE_INTERVAL_SECONDS,
} from "@/types/geo";

const SPEEDS = ["0.5", "1", "2", "4", "8"];

/** Two bars: the pause mark, drawn on the house 20-unit grid. */
function PauseMark({ className }: { className?: string }) {
  return (
    <svg
      viewBox="0 0 20 20"
      className={className}
      fill="currentColor"
      aria-hidden="true"
    >
      <rect x={5} y={4} width={3.5} height={12} rx={1.25} />
      <rect x={11.5} y={4} width={3.5} height={12} rx={1.25} />
    </svg>
  );
}

/** Route time at sample `index`: one sample a second, the last at the end. */
function secondsAt(index: number, status: RouteStatus): number {
  return Math.min(index * SAMPLE_INTERVAL_SECONDS, status.totalSeconds);
}

export function RouteBlock({
  device,
  playback,
  reachable,
  onSpeak,
  t,
}: {
  device: Device;
  playback: RoutePlayback;
  /** Whether the device can take a fix. Play and seek need it. */
  reachable: boolean;
  onSpeak: (spoken: string) => void;
  t: TFunction;
}) {
  const status = playback.status.value;
  const loading = playback.status.phase === "loading";
  const refresh = playback.refresh;
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // The seek thumb while it is dragged, so a status poll does not move it.
  const [draft, setDraft] = useState<number | null>(null);

  const run = useCallback(
    async (call: () => Promise<unknown>, spoken: string) => {
      setBusy(true);
      setError(null);
      try {
        await call();
        await refresh();
        onSpeak(spoken);
      } catch (failure) {
        setError(errorText(failure));
      } finally {
        setBusy(false);
      }
    },
    [refresh, onSpeak],
  );

  const choose = async () => {
    setError(null);
    let path: string | string[] | null;
    try {
      path = await open({
        title: t("deviceState.location.openTitle"),
        multiple: false,
        directory: false,
        filters: [
          {
            name: t("deviceState.location.routeFiles"),
            extensions: [...ROUTE_FILE_EXTENSIONS],
          },
        ],
      });
    } catch (failure) {
      setError(errorText(failure));
      return;
    }
    if (typeof path !== "string") return;
    const chosen = path;
    await run(
      () =>
        invoke<RouteStatus>("load_route", {
          request: { deviceId: device.id, path: chosen },
        }),
      t("deviceState.location.loaded"),
    );
  };

  const playing = status?.state === "playing";
  const speeds = status
    ? Array.from(new Set([...SPEEDS, String(status.speedMultiplier)])).sort(
        (a, b) => Number(a) - Number(b),
      )
    : SPEEDS;
  // The sample the marker is on: the one before the next to send.
  const shown = status ? Math.max(0, status.index - 1) : 0;
  const position = draft ?? shown;
  const last = status ? Math.max(0, status.total - 1) : 0;
  const positionText = status
    ? t("deviceState.location.seekValue", {
        elapsed: formatElapsed(secondsAt(position, status) * 1000),
        total: formatElapsed(status.totalSeconds * 1000),
      })
    : "";

  // The thumb holds the new point until the status that confirms it is in.
  const seek = (index: number) => {
    if (index === shown) {
      setDraft(null);
      return;
    }
    void run(
      () =>
        invoke<RouteStatus>("seek_route", {
          deviceId: device.id,
          index,
        }),
      positionText,
    ).finally(() => setDraft(null));
  };

  return (
    <section className="flex flex-col gap-3">
      <Caption
        aside={
          status
            ? t(`deviceState.location.playbackState.${status.state}`)
            : null
        }
      >
        {t("deviceState.location.route")}
      </Caption>

      {loading && !status ? (
        <Working>{t("deviceState.location.loading")}</Working>
      ) : null}

      {status ? (
        <>
          <div className="flex items-center gap-3">
            <button
              type="button"
              aria-label={
                playing
                  ? t("deviceState.location.pause")
                  : t("deviceState.location.play")
              }
              title={
                playing
                  ? t("deviceState.location.pause")
                  : t("deviceState.location.play")
              }
              disabled={!reachable || busy}
              onClick={() =>
                void (playing
                  ? run(
                      () =>
                        invoke<RouteStatus>("pause_route", {
                          deviceId: device.id,
                        }),
                      t("deviceState.location.pause"),
                    )
                  : run(
                      () =>
                        invoke<RouteStatus>("play_route", {
                          deviceId: device.id,
                        }),
                      t("deviceState.location.play"),
                    ))
              }
              className="pill bg-raised text-ink hover:bg-sunken grid size-14 shrink-0 place-items-center rounded-full"
            >
              {playing ? (
                <PauseMark key="pause" className="sec-confirm size-6" />
              ) : (
                <Play key="play" className="sec-confirm size-6" />
              )}
            </button>
            <RoundButton
              label={t("deviceState.location.stop")}
              disabled={busy || status.state === "idle"}
              onClick={() =>
                void run(
                  () =>
                    invoke<RouteStatus>("stop_route", {
                      deviceId: device.id,
                    }),
                  t("deviceState.location.stop"),
                )
              }
              className="bg-raised size-11"
            >
              <Stop className="size-5" />
            </RoundButton>
            <div className="flex min-w-0 flex-1 flex-col">
              <Range
                value={position}
                min={0}
                max={last}
                label={t("deviceState.location.seek")}
                valueText={positionText}
                disabled={!reachable || busy || last === 0}
                onChange={setDraft}
                onCommit={seek}
              />
              <span className="font-data text-muted flex justify-between gap-2 text-xs">
                <span>{formatElapsed(secondsAt(position, status) * 1000)}</span>
                <span>{formatElapsed(status.totalSeconds * 1000)}</span>
              </span>
            </div>
          </div>

          {reachable ? null : (
            <Note>
              {t("deviceState.location.routeNeedsDevice", {
                name: device.display_name,
              })}
            </Note>
          )}
          {playback.trace.error ? (
            <Note tone="error">
              {t("deviceState.location.fixFailed", {
                message: playback.trace.error,
              })}
            </Note>
          ) : null}

          <Rows>
            <Fact
              label={t("deviceState.location.route")}
              value={
                status.route.name ??
                status.route.source ??
                status.route.format.toUpperCase()
              }
              title={status.route.source ?? undefined}
            />
            <Fact
              label={t("deviceState.location.distance")}
              value={formatDistance(status.route.distanceMetres)}
            />
            <Fact
              label={t("deviceState.location.position")}
              value={t("deviceState.location.of", {
                done: status.index,
                total: status.total,
              })}
            />
            <Row label={t("deviceState.location.speed")}>
              <RowPicker<string>
                label={t("deviceState.location.speed")}
                value={String(status.speedMultiplier)}
                data
                disabled={busy}
                options={speeds.map((speed) => ({
                  value: speed,
                  label: `${speed}×`,
                }))}
                onChange={(next) =>
                  void run(
                    () =>
                      invoke<RouteStatus>("set_route_speed", {
                        deviceId: device.id,
                        multiplier: Number(next),
                      }),
                    `${next}×`,
                  )
                }
              />
            </Row>
            <Row
              label={t("deviceState.location.loop")}
              description={
                status.looping
                  ? t("deviceState.location.looping")
                  : t("deviceState.location.once")
              }
            >
              <Switch
                checked={status.looping}
                disabled={busy}
                label={t("deviceState.location.loop")}
                onChange={(next) =>
                  void run(
                    () =>
                      invoke<RouteStatus>("set_route_looping", {
                        deviceId: device.id,
                        looping: next,
                      }),
                    next
                      ? t("deviceState.location.looping")
                      : t("deviceState.location.once"),
                  )
                }
              />
            </Row>
          </Rows>

          {status.route.warnings.length > 0 ? (
            <Note>
              {t("deviceState.location.routeWarnings", {
                count: status.route.warnings.length,
              })}
              : {status.route.warnings[0]}
            </Note>
          ) : null}
        </>
      ) : loading ? null : (
        <Note>{t("deviceState.location.noRoute")}</Note>
      )}

      <Actions>
        <Pill
          tone={status ? "soft" : "solid"}
          className="h-11"
          disabled={busy}
          onClick={() => void choose()}
        >
          {status
            ? t("deviceState.location.openOther")
            : t("deviceState.location.open")}
        </Pill>
        {status ? (
          <Pill
            tone="ghost"
            data-destructive=""
            className="h-11"
            disabled={busy}
            onClick={() =>
              void run(
                () => invoke<void>("clear_route", { deviceId: device.id }),
                t("deviceState.location.clear"),
              )
            }
          >
            {t("deviceState.location.clear")}
          </Pill>
        ) : null}
      </Actions>

      {error ? <Note tone="error">{error}</Note> : null}
    </section>
  );
}
