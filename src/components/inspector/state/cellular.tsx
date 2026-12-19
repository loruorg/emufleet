"use client";

/**
 * Cellular.
 *
 * The meter is five marks in one construction — a stub for no service, then
 * four rising bars — and every one of them is a control. The bars light one
 * after another from the base, so a change of level reads as the radio
 * climbing or falling.
 *
 * Only registration is genuinely read back from the device. Signal, metering
 * and the SIM's own number are write-only on the console, so they are marked
 * as asked-for rather than dressed up as readings.
 */

import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { type CSSProperties, useCallback, useId, useState } from "react";

import {
  Actions,
  Caption,
  Field,
  Figure,
  RowPicker,
  Rows,
  Segmented,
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
  cellularChannel,
  errorText,
  isReachable,
  useCellular,
  useWriter,
} from "@/hooks/use-device-state";
import type { Device } from "@/types/device";
import {
  type GsmState,
  MAX_RSSI,
  MAX_SIGNAL_PROFILE,
  type RadioState,
  type SmsSent,
  UNKNOWN_SIGNAL,
} from "@/types/state";

const GSM_STATES: GsmState[] = [
  "home",
  "roaming",
  "searching",
  "denied",
  "unregistered",
  "off",
  "on",
];

/** Digits, plus and hash. The emulator refuses anything else on `gsm call`. */
const NUMBER_RE = /^[0-9+#]+$/;

/** Bar heights in a 40-unit box: a stub for no service, then four rising. */
const HEIGHTS = [6, 13, 21, 30, 40];

/** The level a requested signal reads as, 0…4. */
function levelOf(state: RadioState | null): number | null {
  const signal = state?.requested?.signal;
  if (!signal) return null;
  if (signal.kind === "profile") return signal.level;
  if (signal.rssi === UNKNOWN_SIGNAL) return null;
  return Math.round((signal.rssi / MAX_RSSI) * MAX_SIGNAL_PROFILE);
}

/* -------------------------------------------------------------------------
 * Section
 * ---------------------------------------------------------------------- */

export function CellularSummary({
  device,
  t,
}: {
  device: Device;
  t: TFunction;
}) {
  const cellular = useCellular(device);
  const voice = cellular.value?.registration?.voice;
  if (!voice) return <span>{t("deviceState.battery.summaryUnknown")}</span>;
  const level = levelOf(cellular.value);
  return (
    <span>
      {level === null
        ? t(`deviceState.cellular.gsmState.${voice}`)
        : t("deviceState.cellular.summary", {
            state: t(`deviceState.cellular.gsmState.${voice}`),
            level,
          })}
    </span>
  );
}

export function CellularBody({ device, t }: { device: Device; t: TFunction }) {
  const cellular = useCellular(device);
  const writer = useWriter();
  const reachable = isReachable(device);
  const [announcement, setAnnouncement] = useState<string | null>(null);
  const state = cellular.value;
  const locked = !reachable || writer.busy;

  const speak = useCallback(
    (label: string, value: string) => {
      setAnnouncement(t("deviceState.common.announce", { label, value }));
    },
    [t],
  );

  // The live region speaks after the device took the change, never before it
  // and never on a failure (I29).
  const apply = useCallback(
    async (call: () => Promise<RadioState>, label: string, value: string) => {
      const next = await writer.run(cellularChannel, device.id, call);
      if (next) speak(label, value);
    },
    [device.id, writer, speak],
  );

  const register = (patch: { voice?: GsmState; data?: GsmState }) => {
    const [key, value] = Object.entries(patch)[0] as [string, GsmState];
    void apply(
      () =>
        invoke<RadioState>("set_cellular_state", {
          deviceId: device.id,
          cellular: patch,
        }),
      t(`deviceState.cellular.${key}`),
      t(`deviceState.cellular.gsmState.${value}`),
    );
  };

  const gsmOptions = GSM_STATES.map((option) => ({
    value: option,
    label: t(`deviceState.cellular.gsmState.${option}`),
  }));

  return (
    <SectionState
      phase={cellular.phase}
      error={cellular.error}
      hasValue={state !== null && Boolean(state.registration)}
      idleMessage={t("deviceState.common.notRunning", {
        name: device.display_name,
      })}
      loadingMessage={t("deviceState.common.loading")}
      emptyMessage={t("deviceState.cellular.empty")}
      retryLabel={t("deviceState.common.retry")}
      onRetry={() => void cellularChannel.refresh(device.id)}
    >
      {state?.registration ? (
        <>
          <Live message={announcement} />

          <Meter
            level={levelOf(state)}
            disabled={locked}
            t={t}
            onChange={(level) =>
              void apply(
                () =>
                  invoke<RadioState>("set_signal", {
                    deviceId: device.id,
                    signal: { kind: "profile", level },
                  }),
                t("deviceState.cellular.signal"),
                level === 0
                  ? t("deviceState.cellular.noService")
                  : t("deviceState.cellular.signalLevel", { level }),
              )
            }
          />

          <Rows>
            <Row label={t("deviceState.cellular.voice")}>
              <RowPicker<GsmState>
                label={t("deviceState.cellular.voice")}
                value={state.registration.voice}
                disabled={locked}
                options={gsmOptions}
                onChange={(voice) => register({ voice })}
              />
            </Row>
            <Row label={t("deviceState.cellular.data")}>
              <RowPicker<GsmState>
                label={t("deviceState.cellular.data")}
                value={state.registration.data}
                disabled={locked}
                options={gsmOptions}
                onChange={(data) => register({ data })}
              />
            </Row>
          </Rows>

          <Field
            label={t("deviceState.cellular.metered")}
            hint={
              state.requested?.metered == null
                ? t("deviceState.common.requestedWhy")
                : undefined
            }
          >
            <Segmented<"on" | "off">
              label={t("deviceState.cellular.metered")}
              value={
                state.requested?.metered == null
                  ? null
                  : state.requested.metered
                    ? "on"
                    : "off"
              }
              disabled={locked}
              options={[
                { value: "on", label: t("deviceState.cellular.meteredOn") },
                { value: "off", label: t("deviceState.cellular.meteredOff") },
              ]}
              onChange={(next) =>
                void apply(
                  () =>
                    invoke<RadioState>("set_cellular_state", {
                      deviceId: device.id,
                      cellular: { metered: next === "on" },
                    }),
                  t("deviceState.cellular.metered"),
                  next === "on"
                    ? t("deviceState.cellular.meteredOn")
                    : t("deviceState.cellular.meteredOff"),
                )
              }
            />
          </Field>

          <OwnNumber
            device={device}
            current={state.requested?.phoneNumber ?? null}
            disabled={locked}
            t={t}
            onSet={(number) =>
              speak(t("deviceState.cellular.ownNumber"), number)
            }
          />

          <Peer device={device} disabled={!reachable} t={t} onSpeak={speak} />

          <WriteError error={writer.error} />
        </>
      ) : null}
    </SectionState>
  );
}

/* -------------------------------------------------------------------------
 * The meter
 * ---------------------------------------------------------------------- */

function Meter({
  level,
  disabled,
  onChange,
  t,
}: {
  level: number | null;
  disabled: boolean;
  onChange: (level: number) => void;
  t: TFunction;
}) {
  const reading =
    level === null
      ? t("deviceState.common.unknown")
      : level === 0
        ? t("deviceState.cellular.noService")
        : t("deviceState.cellular.signalLevel", { level });

  return (
    <Figure caption={t("deviceState.cellular.signalHelp")}>
      <div
        role="radiogroup"
        aria-label={t("deviceState.cellular.signalMeterLabel", {
          level: level ?? 0,
        })}
        className="flex items-end justify-center gap-0.5"
      >
        {HEIGHTS.map((height, index) => {
          // No service is the only reading that lights the stub alone.
          const lit =
            level !== null && (index === 0 ? level === 0 : index <= level);
          return (
            <button
              // Five fixed marks on one scale, so the index is the identity.
              key={index}
              type="button"
              role="radio"
              aria-checked={level === index}
              aria-label={
                index === 0
                  ? t("deviceState.cellular.noService")
                  : t("deviceState.cellular.signalLevel", { level: index })
              }
              disabled={disabled}
              onClick={() => onChange(index)}
              className="pill text-ink hover:bg-raised flex h-16 w-11 items-end justify-center rounded-2xl pb-2 disabled:opacity-(--disabled)"
            >
              <svg
                viewBox="0 0 22 40"
                width={22}
                height={40}
                aria-hidden="true"
                focusable="false"
                className="block"
              >
                <rect
                  x={0}
                  y={40 - height}
                  width={22}
                  height={height}
                  rx={5}
                  className="sec-bar"
                  data-on={lit}
                  style={{ "--i": index } as CSSProperties}
                />
              </svg>
            </button>
          );
        })}
      </div>
      <span
        key={reading}
        className="tick-in font-data text-ink inline-block text-sm"
      >
        {reading}
      </span>
    </Figure>
  );
}

/* -------------------------------------------------------------------------
 * Numbers, messages and calls
 * ---------------------------------------------------------------------- */

function OwnNumber({
  device,
  current,
  disabled,
  onSet,
  t,
}: {
  device: Device;
  current: string | null;
  disabled: boolean;
  onSet: (number: string) => void;
  t: TFunction;
}) {
  const [value, setValue] = useState(current ?? "");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const id = useId();

  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    const number = value.trim();
    if (!NUMBER_RE.test(number)) {
      setError(t("deviceState.cellular.numberInvalid"));
      return;
    }
    setError(null);
    setBusy(true);
    try {
      const next = await invoke<RadioState>("set_phone_number", {
        deviceId: device.id,
        number,
      });
      cellularChannel.put(device.id, next);
      onSet(number);
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form onSubmit={submit}>
      <Field
        label={t("deviceState.cellular.ownNumber")}
        htmlFor={id}
        hint={t("deviceState.cellular.ownNumberHelp")}
        error={error}
      >
        <div className="flex gap-2">
          <TextInput
            id={id}
            data
            value={value}
            disabled={disabled}
            inputMode="tel"
            aria-invalid={error !== null || undefined}
            onChange={(event) => setValue(event.target.value)}
            placeholder={t("deviceState.cellular.ownNumberPlaceholder")}
          />
          <Pill type="submit" className="h-11" disabled={disabled || busy}>
            {busy
              ? t("deviceState.common.applying")
              : t("deviceState.common.apply")}
          </Pill>
        </div>
      </Field>
    </form>
  );
}

function Peer({
  device,
  disabled,
  onSpeak,
  t,
}: {
  device: Device;
  disabled: boolean;
  onSpeak: (label: string, value: string) => void;
  t: TFunction;
}) {
  const numberId = useId();
  const messageId = useId();
  const [number, setNumber] = useState("+15551234567");
  const [message, setMessage] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [ringing, setRinging] = useState<string | null>(null);

  const guard = (): string | null => {
    const trimmed = number.trim();
    if (!NUMBER_RE.test(trimmed)) {
      setError(t("deviceState.cellular.numberInvalid"));
      return null;
    }
    setError(null);
    return trimmed;
  };

  const send = async () => {
    const to = guard();
    if (!to) return;
    if (message.trim().length === 0) {
      setError(t("deviceState.cellular.messageEmpty"));
      return;
    }
    setBusy(true);
    try {
      const sent = await invoke<SmsSent>("send_sms", {
        deviceId: device.id,
        number: to,
        message,
      });
      const line = sent?.escapedNonBmp
        ? `${t("deviceState.cellular.sent", { number: to })} ${t("deviceState.cellular.escaped")}`
        : t("deviceState.cellular.sent", { number: to });
      setStatus(line);
      onSpeak(t("deviceState.cellular.message"), line);
      setMessage("");
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  };

  const call = async () => {
    const to = guard();
    if (!to) return;
    setBusy(true);
    try {
      await invoke<void>("place_call", { deviceId: device.id, number: to });
      setRinging(to);
      const line = t("deviceState.cellular.ringing", { number: to });
      setStatus(line);
      onSpeak(t("deviceState.cellular.call"), line);
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  };

  const hangUp = async () => {
    if (!ringing) return;
    setBusy(true);
    try {
      await invoke<void>("end_call", { deviceId: device.id, number: ringing });
      const line = t("deviceState.cellular.ended", { number: ringing });
      setStatus(line);
      onSpeak(t("deviceState.cellular.endCall"), line);
      setRinging(null);
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="flex flex-col gap-3">
      <Caption>{t("deviceState.cellular.peer")}</Caption>
      <Field
        label={t("deviceState.cellular.peerNumber")}
        htmlFor={numberId}
        hint={t("deviceState.cellular.peerHelp")}
      >
        <TextInput
          id={numberId}
          data
          value={number}
          disabled={disabled}
          inputMode="tel"
          onChange={(event) => setNumber(event.target.value)}
          placeholder={t("deviceState.cellular.peerPlaceholder")}
        />
      </Field>

      <Field label={t("deviceState.cellular.message")} htmlFor={messageId}>
        <TextInput
          id={messageId}
          value={message}
          disabled={disabled}
          onChange={(event) => setMessage(event.target.value)}
          placeholder={t("deviceState.cellular.messagePlaceholder")}
        />
      </Field>

      <Actions>
        <Pill
          className="h-11"
          disabled={disabled || busy}
          onClick={() => void send()}
        >
          {t("deviceState.cellular.send")}
        </Pill>
        {ringing ? (
          <Pill
            tone="ghost"
            data-destructive=""
            className="sec-arrive h-11"
            disabled={disabled || busy}
            onClick={() => void hangUp()}
          >
            {t("deviceState.cellular.endCall")}
          </Pill>
        ) : (
          <Pill
            className="h-11"
            disabled={disabled || busy}
            onClick={() => void call()}
          >
            {t("deviceState.cellular.call")}
          </Pill>
        )}
      </Actions>

      {error ? (
        <Note tone="error">{error}</Note>
      ) : status ? (
        <p key={status} className="sec-arrive text-ink text-xs text-pretty">
          {status}
        </p>
      ) : null}
    </section>
  );
}
