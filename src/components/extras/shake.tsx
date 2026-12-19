"use client";

import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { useState } from "react";

import { Pill, Row } from "@/components/phone/screen";
import { messageOf } from "@/hooks/use-fleet";
import { usePaused } from "@/hooks/use-paused";
import i18n from "@/i18n";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import type { Device } from "@/types/device";

/** Shake a device: a short burst on its accelerometer. */
export async function shakeDevice(device: Device): Promise<void> {
  try {
    await invoke("shake_device", { id: device.id });
    showSuccessToast(
      i18n.t("extras.shake.done", { name: device.display_name }),
    );
  } catch (failure) {
    showErrorToast(
      i18n.t("extras.shake.failed", { name: device.display_name }),
      messageOf(failure),
    );
  }
}

/** The Shake row of the sensors section. */
export function ShakeRow({ device, t }: { device: Device; t: TFunction }) {
  const paused = usePaused(device.id);
  const [busy, setBusy] = useState(false);
  const ready = device.status === "running" && !paused;
  return (
    <Row label={t("extras.shake.label")} description={t("extras.shake.note")}>
      <Pill
        size="sm"
        disabled={!ready || busy}
        onClick={async () => {
          setBusy(true);
          await shakeDevice(device);
          setBusy(false);
        }}
      >
        {t("extras.shake.action")}
      </Pill>
    </Row>
  );
}
