"use client";

/**
 * Sensors, rotation, folding and the fingerprint reader.
 *
 * Nothing here is hard-coded: the list comes from the running device, so a
 * Pixel 9a's nineteen sensors and a bare AOSP image's six both render
 * correctly, and a sensor switched off in `config.ini` is disabled rather
 * than offered and left to fail.
 *
 * Each part shows what the device reports, read when the panel opens and
 * again after each write. On a stopped device the last reading stays on
 * screen, every control is disabled, and the panel says why.
 *
 * - `sensors-tilt.tsx`: the tilt pad and its dials.
 * - `sensors-physical.tsx`: rotation, the guest screen and the posture.
 * - `sensors-list.tsx`: every other sensor.
 * - `sensors-finger.tsx`: the fingerprint reader.
 */

import type { TFunction } from "i18next";
import { useCallback, useState } from "react";
import { ShakeRow } from "@/components/extras/shake";
import { Rows } from "@/components/inspector/kit";
import { Fingerprint } from "@/components/inspector/state/sensors-finger";
import { SensorList } from "@/components/inspector/state/sensors-list";
import { Physical } from "@/components/inspector/state/sensors-physical";
import { TiltPad } from "@/components/inspector/state/sensors-tilt";
import { Live, SectionState } from "@/components/inspector/state/shared";
import {
  isReachable,
  sensorChannel,
  useSensors,
} from "@/hooks/use-device-state";
import type { Device } from "@/types/device";

/** `6 on`: how many sensors the device will answer for. */
export function SensorsSummary({
  device,
  t,
}: {
  device: Device;
  t: TFunction;
}) {
  const sensors = useSensors(device);
  const list = sensors.value?.sensors;
  if (!Array.isArray(list))
    return <span>{t("deviceState.battery.summaryUnknown")}</span>;
  const enabled = list.filter((sensor) => sensor?.enabled).length;
  return <span>{t("deviceState.sensors.summaryOn", { count: enabled })}</span>;
}

export function SensorsBody({ device, t }: { device: Device; t: TFunction }) {
  const sensors = useSensors(device);
  const reachable = isReachable(device);
  const [announcement, setAnnouncement] = useState<string | null>(null);
  const value = sensors.value;
  const ready = value !== null && Array.isArray(value.sensors);

  const speak = useCallback(
    (label: string, spoken: string) => {
      setAnnouncement(
        t("deviceState.common.announce", { label, value: spoken }),
      );
    },
    [t],
  );

  const parts = { device, reachable, t, onSpeak: speak };

  return (
    <SectionState
      phase={sensors.phase}
      error={sensors.error}
      hasValue={ready && value.sensors.length > 0}
      idleMessage={t("deviceState.common.notRunning", {
        name: device.display_name,
      })}
      loadingMessage={t("deviceState.common.loading")}
      emptyMessage={t("deviceState.sensors.empty")}
      retryLabel={t("deviceState.common.retry")}
      onRetry={() => void sensorChannel.refresh(device.id)}
    >
      {ready ? (
        <>
          <Live message={announcement} />
          <TiltPad sensors={value} {...parts} />
          <Rows>
            <ShakeRow device={device} t={t} />
          </Rows>
          <Physical sensors={value} {...parts} />
          <SensorList sensors={value} {...parts} />
          <Fingerprint {...parts} />
        </>
      ) : null}
    </SectionState>
  );
}
