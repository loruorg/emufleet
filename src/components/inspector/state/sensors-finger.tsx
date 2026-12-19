"use client";

/**
 * The fingerprint reader.
 *
 * The console can press and lift a finger but cannot read the reader, so the
 * finger shown is EmuFleet's record of what it last sent. It lives in the
 * shared device store, so the palette and this panel agree.
 */

import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { useId, useState } from "react";
import { Caption, Field, TextInput } from "@/components/inspector/kit";
import { Note } from "@/components/inspector/state/shared";
import { Pill } from "@/components/phone/screen";
import { errorText, fingerChannel, useFinger } from "@/hooks/use-device-state";
import type { Device } from "@/types/device";
import type { FingerOutcome } from "@/types/sensors";

/** The largest id the backend takes: a `u32`. */
const MAX_FINGER_ID = 4_294_967_295;

/** The finger id in `draft`, or why there is none. */
function parseFingerId(
  draft: string,
): { id: number } | { problem: "empty" | "invalid" } {
  const text = draft.trim();
  if (text === "") return { problem: "empty" };
  const id = Number(text);
  return Number.isInteger(id) && id >= 1 && id <= MAX_FINGER_ID
    ? { id }
    : { problem: "invalid" };
}

export function Fingerprint({
  device,
  reachable,
  onSpeak,
  t,
}: {
  device: Device;
  reachable: boolean;
  onSpeak: (label: string, value: string) => void;
  t: TFunction;
}) {
  const fingerField = useId();
  const finger = useFinger(device).value;
  const [draft, setDraft] = useState("1");
  const [warning, setWarning] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const held = finger?.state === "touching" ? finger.fingerId : null;
  const parsed = parseFingerId(draft);
  const reason = !reachable
    ? t("deviceState.sensors.stopped", { name: device.display_name })
    : held === null && "problem" in parsed
      ? parsed.problem === "empty"
        ? t("deviceState.sensors.fingerEmpty")
        : t("deviceState.sensors.fingerInvalid")
      : null;

  const act = async (call: () => Promise<FingerOutcome>, touchId?: number) => {
    setBusy(true);
    setError(null);
    try {
      const outcome = await call();
      fingerChannel.put(device.id, outcome.state);
      setWarning(
        touchId !== undefined && !outcome.plausiblyEnrolled
          ? t("deviceState.sensors.fingerNotEnrolled", { id: touchId })
          : null,
      );
      onSpeak(
        t("deviceState.sensors.fingerprint"),
        outcome.state.state === "touching"
          ? t("deviceState.sensors.fingerDown", {
              id: outcome.state.fingerId,
            })
          : t("deviceState.sensors.fingerUp"),
      );
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  };

  const touch = () => {
    if (!("id" in parsed)) return;
    const fingerId = parsed.id;
    void act(
      () =>
        invoke<FingerOutcome>("touch_finger", {
          deviceId: device.id,
          fingerId,
        }),
      fingerId,
    );
  };

  const lift = () =>
    void act(() =>
      invoke<FingerOutcome>("remove_finger", { deviceId: device.id }),
    );

  return (
    <section className="flex flex-col gap-3">
      <Caption>{t("deviceState.sensors.fingerprint")}</Caption>
      <div className="flex items-end gap-2">
        <Field
          label={t("deviceState.sensors.fingerId")}
          htmlFor={fingerField}
          className="w-[5.5rem] shrink-0"
        >
          <TextInput
            id={fingerField}
            data
            inputMode="numeric"
            value={held === null ? draft : String(held)}
            disabled={held !== null || !reachable}
            aria-invalid={(held === null && "problem" in parsed) || undefined}
            onChange={(event) => setDraft(event.target.value)}
          />
        </Field>
        {held !== null ? (
          <Pill
            tone="solid"
            className="sec-arrive h-11 min-w-0 flex-1"
            disabled={busy || !reachable}
            onClick={lift}
          >
            {t("deviceState.sensors.lift")}
          </Pill>
        ) : (
          <Pill
            className="h-11 min-w-0 flex-1"
            disabled={busy || reason !== null}
            onClick={touch}
          >
            <span className="truncate">
              {"id" in parsed
                ? t("deviceState.sensors.touch", { id: parsed.id })
                : t("deviceState.sensors.touchNone")}
            </span>
          </Pill>
        )}
      </div>
      <p key={String(held)} className="sec-arrive text-ink text-sm">
        {held !== null
          ? t("deviceState.sensors.fingerDown", { id: held })
          : t("deviceState.sensors.fingerUp")}
      </p>
      {error ? (
        <Note tone="error">{error}</Note>
      ) : (
        <Note>
          {reason ??
            (held !== null ? warning : null) ??
            t("deviceState.sensors.fingerHelp")}
        </Note>
      )}
    </section>
  );
}
