"use client";

/**
 * Network shaping.
 *
 * The figure is a set of signal bars read off the device's own shaped rate:
 * a GSM link lights one bar, LTE lights all four, and a change of link steps
 * the bars up or down one at a time. The rows under it say how much; the
 * bars say what it feels like. Nothing here pretends to be measured traffic.
 */

import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { useCallback, useId, useMemo, useState } from "react";

import {
  Actions,
  Fact,
  Field,
  Figure,
  RowPicker,
  Rows,
  SignalBars,
  TextInput,
} from "@/components/inspector/kit";
import {
  Live,
  Note,
  SectionState,
  WriteError,
} from "@/components/inspector/state/shared";
import { Pill, Row } from "@/components/phone/screen";
import {
  isReachable,
  networkChannel,
  useNetwork,
  useNetworkProfiles,
  useWriter,
} from "@/hooks/use-device-state";
import { formatBits } from "@/lib/format";
import { clamp01 } from "@/lib/motion";
import type { Device } from "@/types/device";
import type {
  LinkProfile,
  NetworkProfileInfo,
  NetworkShaping,
  NetworkState,
} from "@/types/state";

const CUSTOM = "__custom";
const BARS = 4;

/**
 * A whole, non-negative number typed into a field, or null. An empty field is
 * null, never 0: 0 means "no shaping", which nobody typed. Pure.
 */
function wholeNumber(text: string): number | null {
  const trimmed = text.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const value = Number(trimmed);
  return Number.isSafeInteger(value) ? value : null;
}

/**
 * Bars for a shaped link: a compressed log of the download rate between
 * 10 kbit/s and 50 Mbit/s. Unshaped (0) is a full set.
 */
function barsFor(state: NetworkState): number {
  const down = state.downloadBitsPerSecond;
  if (!Number.isFinite(down) || down <= 0) return BARS;
  const lo = Math.log10(10_000);
  const hi = Math.log10(50_000_000);
  const height = clamp01((Math.log10(Math.max(down, 1)) - lo) / (hi - lo));
  return 1 + Math.floor(height * (BARS - 0.001));
}

/** Two profiles can share a label ("no limit"); the id tells them apart. */
function optionLabels(
  profiles: NetworkProfileInfo[],
): Map<LinkProfile, string> {
  const counts = new Map<string, number>();
  for (const row of profiles) {
    counts.set(row.label, (counts.get(row.label) ?? 0) + 1);
  }
  return new Map(
    profiles.map((row) => [
      row.profile,
      (counts.get(row.label) ?? 0) > 1
        ? `${row.label} (${row.profile})`
        : row.label,
    ]),
  );
}

/* -------------------------------------------------------------------------
 * Section
 * ---------------------------------------------------------------------- */

export function NetworkSummary({
  device,
  t,
}: {
  device: Device;
  t: TFunction;
}) {
  const network = useNetwork(device);
  const profiles = useNetworkProfiles();
  const state = network.value;
  if (!state) return <span>{t("deviceState.battery.summaryUnknown")}</span>;
  if (!state.profile) return <span>{t("deviceState.network.custom")}</span>;
  if (!(state.downloadBitsPerSecond > 0))
    return <span>{t("deviceState.network.summaryUnshaped")}</span>;
  const info = profiles.value?.find((row) => row.profile === state.profile);
  return <span>{info ? info.label : state.profile.toUpperCase()}</span>;
}

export function NetworkBody({ device, t }: { device: Device; t: TFunction }) {
  const network = useNetwork(device);
  const profiles = useNetworkProfiles();
  const writer = useWriter();
  const reachable = isReachable(device);
  const [announcement, setAnnouncement] = useState<string | null>(null);
  const [custom, setCustom] = useState(false);
  const state = network.value;
  const list = profiles.value ?? [];
  const labels = useMemo(() => optionLabels(list), [list]);

  const apply = useCallback(
    async (shaping: NetworkShaping, spoken: string) => {
      const next = await writer.run(networkChannel, device.id, () =>
        invoke<NetworkState>("set_network_profile", {
          deviceId: device.id,
          shaping,
        }),
      );
      if (next) {
        setAnnouncement(
          t("deviceState.common.announce", {
            label: t("deviceState.network.title"),
            value: spoken,
          }),
        );
      }
    },
    [device.id, writer, t],
  );

  const unshaped = t("deviceState.network.unshaped");
  const name = state
    ? state.profile
      ? (labels.get(state.profile) ?? state.profile.toUpperCase())
      : t("deviceState.network.mixed")
    : "";

  return (
    <SectionState
      phase={network.phase}
      error={network.error}
      hasValue={state !== null}
      idleMessage={t("deviceState.common.notRunning", {
        name: device.display_name,
      })}
      loadingMessage={t("deviceState.common.loading")}
      emptyMessage={t("deviceState.network.empty")}
      retryLabel={t("deviceState.common.retry")}
      onRetry={() => void networkChannel.refresh(device.id)}
    >
      {state ? (
        <>
          <Live message={announcement} />

          <Figure caption={t("deviceState.network.barsCaption")}>
            <SignalBars
              level={barsFor(state)}
              max={BARS}
              size={64}
              label={t("deviceState.network.barsLabel", {
                level: barsFor(state),
                max: BARS,
              })}
            />
            <span
              key={name}
              className="tick-in text-ink inline-block text-lg font-medium"
            >
              {name}
            </span>
          </Figure>

          <Rows>
            <Row label={t("deviceState.network.profile")}>
              <RowPicker<string>
                label={t("deviceState.network.profile")}
                value={custom ? CUSTOM : (state.profile ?? CUSTOM)}
                disabled={!reachable || writer.busy}
                options={[
                  ...list.map((row) => ({
                    value: row.profile as string,
                    label: labels.get(row.profile) ?? row.label,
                  })),
                  { value: CUSTOM, label: t("deviceState.network.custom") },
                ]}
                onChange={(next) => {
                  if (next === CUSTOM) {
                    setCustom(true);
                    return;
                  }
                  setCustom(false);
                  const profile = next as LinkProfile;
                  void apply(
                    {
                      speed: { kind: "profile", profile },
                      delay: { kind: "profile", profile },
                    },
                    labels.get(profile) ?? next,
                  );
                }}
              />
            </Row>
            <Fact
              label={t("deviceState.network.down")}
              value={formatBits(state.downloadBitsPerSecond, unshaped)}
            />
            <Fact
              label={t("deviceState.network.up")}
              value={formatBits(state.uploadBitsPerSecond, unshaped)}
            />
            <Fact
              label={t("deviceState.network.latency")}
              value={
                state.minLatencyMs === state.maxLatencyMs
                  ? t("deviceState.network.fixed", {
                      value: state.minLatencyMs,
                    })
                  : t("deviceState.network.latencyRange", {
                      min: state.minLatencyMs,
                      max: state.maxLatencyMs,
                    })
              }
            />
          </Rows>

          {profiles.phase === "error" ? (
            <Note tone="error">{t("deviceState.network.profilesFailed")}</Note>
          ) : null}

          {custom ? (
            <CustomShaping
              state={state}
              disabled={!reachable || writer.busy}
              busy={writer.busy}
              t={t}
              onApply={(shaping, spoken) => void apply(shaping, spoken)}
              onCancel={() => setCustom(false)}
            />
          ) : (
            <LaunchFlags profile={state.profile} profiles={list} t={t} />
          )}

          <WriteError error={writer.error} />
        </>
      ) : null}
    </SectionState>
  );
}

function LaunchFlags({
  profile,
  profiles,
  t,
}: {
  profile: LinkProfile | null;
  profiles: NetworkProfileInfo[];
  t: TFunction;
}) {
  const info = profile ? profiles.find((row) => row.profile === profile) : null;
  if (!info || info.launchFlags.length === 0) return null;
  return (
    <p className="text-muted text-xs break-words">
      {t("deviceState.network.launchFlagsLabel")}{" "}
      <span className="font-data">{info.launchFlags.join(" ")}</span>
    </p>
  );
}

/* -------------------------------------------------------------------------
 * Custom shaping
 * ---------------------------------------------------------------------- */

function CustomShaping({
  state,
  disabled,
  busy,
  t,
  onApply,
  onCancel,
}: {
  state: NetworkState;
  disabled: boolean;
  busy: boolean;
  t: TFunction;
  onApply: (shaping: NetworkShaping, spoken: string) => void;
  onCancel: () => void;
}) {
  const ids = useId();
  const [up, setUp] = useState(() =>
    String(Math.round(state.uploadBitsPerSecond / 1000)),
  );
  const [down, setDown] = useState(() =>
    String(Math.round(state.downloadBitsPerSecond / 1000)),
  );
  const [min, setMin] = useState(() => String(state.minLatencyMs));
  const [max, setMax] = useState(() => String(state.maxLatencyMs));
  const [error, setError] = useState<string | null>(null);

  const values = [up, down, min, max].map(wholeNumber);
  const empty = [up, down, min, max].some((text) => text.trim().length === 0);

  const submit = (event: React.FormEvent) => {
    event.preventDefault();
    const [upKbits, downKbits, minMs, maxMs] = values;
    if (
      upKbits === null ||
      downKbits === null ||
      minMs === null ||
      maxMs === null ||
      minMs > maxMs
    ) {
      setError(t("deviceState.network.customInvalid"));
      return;
    }
    setError(null);
    onApply(
      {
        speed: { kind: "custom", upKbits, downKbits },
        delay: { kind: "custom", minMs, maxMs },
      },
      t("deviceState.network.mixed"),
    );
  };

  const fields: {
    key: string;
    label: string;
    value: string;
    set: (next: string) => void;
  }[] = [
    {
      key: "down",
      label: t("deviceState.network.customDown"),
      value: down,
      set: setDown,
    },
    {
      key: "up",
      label: t("deviceState.network.customUp"),
      value: up,
      set: setUp,
    },
    {
      key: "min",
      label: t("deviceState.network.customMin"),
      value: min,
      set: setMin,
    },
    {
      key: "max",
      label: t("deviceState.network.customMax"),
      value: max,
      set: setMax,
    },
  ];

  return (
    <form onSubmit={submit} className="sec-arrive flex flex-col gap-3">
      <div className="grid grid-cols-2 gap-3 [&>*]:min-w-0">
        {fields.map((field) => (
          <Field
            key={field.key}
            label={field.label}
            htmlFor={`${ids}-${field.key}`}
          >
            <TextInput
              id={`${ids}-${field.key}`}
              data
              value={field.value}
              inputMode="numeric"
              aria-invalid={error !== null || undefined}
              onChange={(event) => field.set(event.target.value)}
            />
          </Field>
        ))}
      </div>
      {error ? (
        <Note tone="error">{error}</Note>
      ) : empty ? (
        <Note>{t("deviceState.network.customEmpty")}</Note>
      ) : (
        <Note>{t("deviceState.network.customHelp")}</Note>
      )}
      <Actions fill>
        <Pill
          type="submit"
          tone="solid"
          className="h-11"
          disabled={disabled || empty}
        >
          {busy
            ? t("deviceState.common.applying")
            : t("deviceState.common.apply")}
        </Pill>
        <Pill tone="ghost" className="h-11" onClick={onCancel}>
          {t("deviceState.common.cancel")}
        </Pill>
      </Actions>
    </form>
  );
}
