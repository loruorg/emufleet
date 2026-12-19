"use client";

/**
 * Every sensor except the accelerometer, which the tilt pad drives.
 *
 * A row opens to the device's reading, one field and one dial per value.
 * Apply sends only a complete set of numbers: an empty field is not zero, so
 * Apply stays off and says why until each field holds a number.
 */

import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { useEffect, useId, useState } from "react";
import {
  Actions,
  Caption,
  Dial,
  Field,
  Rows,
  TextInput,
} from "@/components/inspector/kit";
import { G } from "@/components/inspector/state/sensors-tilt";
import { Note } from "@/components/inspector/state/shared";
import { Pill } from "@/components/phone/screen";
import { errorText } from "@/hooks/use-device-state";
import { cn } from "@/lib/utils";
import type { Device } from "@/types/device";
import type { DeviceSensors, SensorInfo, SensorReading } from "@/types/sensors";

/**
 * The span a dial draws for a unit. This is the dial's scale, not a sensor
 * limit: a value past it pins the needle and the number still reads true.
 */
const DIAL_SCALE: Record<string, [number, number]> = {
  "m/s²": [-2 * G, 2 * G],
  "rad/s": [-10, 10],
  µT: [-100, 100],
  rad: [-Math.PI, Math.PI],
  "°C": [-20, 60],
  cm: [0, 10],
  lx: [0, 1000],
  hPa: [870, 1090],
  "%": [0, 100],
  bpm: [0, 220],
  "°": [0, 360],
};

function scaleFor(unit: string | null): [number, number] | null {
  return unit ? (DIAL_SCALE[unit] ?? null) : null;
}

/** Why Apply cannot send the draft, or null when it can. */
function draftProblem(draft: string[]): "empty" | "notANumber" | null {
  if (draft.some((entry) => entry.trim() === "")) return "empty";
  if (draft.some((entry) => !Number.isFinite(Number(entry)))) {
    return "notANumber";
  }
  return null;
}

export function SensorList({
  device,
  sensors,
  reachable,
  onSpeak,
  t,
}: {
  device: Device;
  sensors: DeviceSensors;
  reachable: boolean;
  onSpeak: (label: string, value: string) => void;
  t: TFunction;
}) {
  const [open, setOpen] = useState<string | null>(null);
  const rest = sensors.sensors.filter(
    (sensor) => sensor && sensor.name !== "acceleration",
  );

  if (rest.length === 0) return null;

  return (
    <section className="flex flex-col gap-3">
      <Caption
        aside={t("deviceState.sensors.allCount", { count: rest.length })}
      >
        {t("deviceState.sensors.all")}
      </Caption>
      <Rows label={t("deviceState.sensors.all")}>
        {rest.map((sensor) => (
          <SensorRow
            key={sensor.name}
            device={device}
            sensor={sensor}
            reachable={reachable}
            open={open === sensor.name}
            onToggle={() => setOpen(open === sensor.name ? null : sensor.name)}
            onSpeak={onSpeak}
            t={t}
          />
        ))}
      </Rows>
    </section>
  );
}

function SensorRow({
  device,
  sensor,
  reachable,
  open,
  onToggle,
  onSpeak,
  t,
}: {
  device: Device;
  sensor: SensorInfo;
  reachable: boolean;
  open: boolean;
  onToggle: () => void;
  onSpeak: (label: string, value: string) => void;
  t: TFunction;
}) {
  const [reading, setReading] = useState<number[] | null>(null);
  const [draft, setDraft] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const rowId = useId();

  useEffect(() => {
    if (!open || !sensor.enabled || !reachable) return;
    let live = true;
    setError(null);
    invoke<SensorReading>("get_sensor", {
      deviceId: device.id,
      name: sensor.name,
    })
      .then((value) => {
        if (!live) return;
        const values = Array.isArray(value?.values) ? value.values : [];
        setReading(values);
        setDraft(values.map((entry) => String(entry)));
      })
      .catch((failure: unknown) => {
        if (live) setError(errorText(failure));
      });
    return () => {
      live = false;
    };
  }, [open, sensor.enabled, sensor.name, device.id, reachable]);

  const problem = draftProblem(draft);
  const reason = !reachable
    ? t("deviceState.sensors.stopped", { name: device.display_name })
    : problem === "empty"
      ? t("deviceState.sensors.emptyValue")
      : problem === "notANumber"
        ? t("deviceState.sensors.notANumber")
        : null;

  const apply = async (event: React.FormEvent) => {
    event.preventDefault();
    if (reason || draft.length === 0) return;
    const values = draft.map(Number);
    setBusy(true);
    setError(null);
    try {
      const next = await invoke<SensorReading>("set_sensor", {
        deviceId: device.id,
        name: sensor.name,
        values,
      });
      const settled = Array.isArray(next?.values) ? next.values : values;
      setReading(settled);
      setDraft(settled.map((entry) => String(entry)));
      onSpeak(sensor.name, settled.join(", "));
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  };

  const unit = sensor.profile?.unit ?? null;
  const axes = sensor.profile?.axes ?? [];
  const scale = scaleFor(unit);
  const shownReading = reading
    ? `${reading.map((value) => value.toFixed(2)).join(" · ")}${unit ? ` ${unit}` : ""}`
    : t("deviceState.sensors.edit");

  return (
    <div className="group-row">
      <button
        type="button"
        onClick={onToggle}
        aria-expanded={open}
        aria-controls={rowId}
        disabled={!sensor.enabled}
        // The phone row's own hover and press, only while the row can open.
        data-pressable={sensor.enabled || undefined}
        className="group-row flex min-h-12 w-full items-center gap-3 px-4 py-2 text-left disabled:cursor-default"
      >
        <span
          className={cn(
            "font-data min-w-0 flex-1 truncate text-sm",
            sensor.enabled ? "text-ink" : "text-faint",
          )}
          title={sensor.name}
        >
          {sensor.name}
        </span>
        <span className="font-data text-muted max-w-[50%] shrink-0 truncate text-xs">
          {sensor.enabled ? shownReading : t("deviceState.sensors.off")}
        </span>
        {sensor.enabled ? (
          <svg
            viewBox="0 0 20 20"
            className="sensor-chevron text-faint size-4 shrink-0"
            data-open={open}
            fill="none"
            stroke="currentColor"
            strokeWidth={1.8}
            strokeLinecap="round"
            strokeLinejoin="round"
            aria-hidden="true"
          >
            <path d="m7.5 4.5 5.5 5.5-5.5 5.5" />
          </svg>
        ) : null}
      </button>

      {open && sensor.enabled ? (
        <form
          id={rowId}
          onSubmit={apply}
          className="sec-arrive flex flex-col gap-3 px-4 pt-1 pb-4"
        >
          {scale && draft.length > 0 && draft.length <= 4 ? (
            <div
              className={cn(
                "grid justify-items-center gap-2",
                draft.length === 1
                  ? "grid-cols-1"
                  : draft.length === 2
                    ? "grid-cols-2"
                    : draft.length === 3
                      ? "grid-cols-3"
                      : "grid-cols-4",
              )}
            >
              {draft.map((entry, index) => {
                const typed = Number(entry);
                return (
                  <Dial
                    // Fixed arity per sensor, so position is the identity.
                    key={index}
                    label={axes[index] ?? String(index + 1)}
                    value={
                      entry.trim() !== "" && Number.isFinite(typed)
                        ? typed
                        : (reading?.[index] ?? null)
                    }
                    min={scale[0]}
                    max={scale[1]}
                    decimals={2}
                    size={draft.length === 4 ? 64 : 80}
                  />
                );
              })}
            </div>
          ) : null}
          <div className="grid grid-cols-3 gap-2 [&>*]:min-w-0">
            {draft.map((entry, index) => (
              <Field
                // Fixed arity per sensor, so position is the identity.
                key={index}
                label={axes[index] ?? String(index + 1)}
                htmlFor={`${rowId}-${index}`}
              >
                <TextInput
                  id={`${rowId}-${index}`}
                  data
                  value={entry}
                  inputMode="decimal"
                  disabled={!reachable}
                  aria-invalid={entry.trim() === "" || undefined}
                  aria-label={t("deviceState.sensors.valueFor", {
                    name: sensor.name,
                    index: axes[index] ?? index + 1,
                  })}
                  onChange={(event) =>
                    setDraft((prev) =>
                      prev.map((old, at) =>
                        at === index ? event.target.value : old,
                      ),
                    )
                  }
                  className="px-2.5"
                />
              </Field>
            ))}
          </div>
          {unit ? (
            <p className="text-muted text-xs">
              {t("deviceState.sensors.unit", { unit })}
            </p>
          ) : null}
          {error ? <Note tone="error">{error}</Note> : null}
          <Actions>
            <Pill
              type="submit"
              className="h-11"
              disabled={busy || draft.length === 0 || reason !== null}
              aria-describedby={reason ? `${rowId}-why` : undefined}
            >
              {busy
                ? t("deviceState.common.applying")
                : t("deviceState.common.apply")}
            </Pill>
          </Actions>
          {reason ? (
            <p id={`${rowId}-why`} className="text-muted text-xs">
              {reason}
            </p>
          ) : null}
        </form>
      ) : null}
    </div>
  );
}
