"use client";

import { useTranslation } from "react-i18next";

import { askLink } from "@/components/extras/open-link";
import { shakeDevice } from "@/components/extras/shake";
import type { IconName } from "@/components/icons";
import { pauseDevice, resumeDevice, usePaused } from "@/hooks/use-paused";
import type { Device } from "@/types/device";

/** One row of the device menu. */
export interface ExtraRow {
  key: string;
  icon: IconName;
  label: string;
  /** Why the row cannot run now, or `null` when it can. */
  reason: string | null;
  run: () => void;
}

/** Pause or Resume, Shake and Open link, for the device menu. */
export function useExtraMenuRows(
  device: Device,
  close: () => void,
): ExtraRow[] {
  const { t } = useTranslation();
  const paused = usePaused(device.id);
  const running = device.status === "running";
  const needsRunning = running ? null : t("vmstate.needsRunning");
  const needsLive = needsRunning ?? (paused ? t("vmstate.needsResume") : null);

  return [
    paused
      ? {
          key: "resume",
          icon: "play",
          label: t("vmstate.resume"),
          reason: needsRunning,
          run: () => {
            close();
            void resumeDevice(device);
          },
        }
      : {
          key: "pause",
          icon: "pause",
          label: t("vmstate.pause"),
          reason: needsRunning,
          run: () => {
            close();
            void pauseDevice(device);
          },
        },
    {
      key: "shake",
      icon: "shake",
      label: t("extras.shake.label"),
      reason: needsLive,
      run: () => {
        close();
        void shakeDevice(device);
      },
    },
    {
      key: "link",
      icon: "link",
      label: t("extras.link.menu"),
      reason: needsLive,
      run: () => {
        close();
        askLink(device);
      },
    },
  ];
}
