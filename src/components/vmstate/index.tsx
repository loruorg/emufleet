"use client";

import { useTranslation } from "react-i18next";

import { commands } from "@/components/command-palette/registry";
import {
  isPaused,
  pauseDevice,
  resumeDevice,
  usePausedIds,
} from "@/hooks/use-paused";

/**
 * Pause and Resume in the command palette. The device menu, the batch dock,
 * the device screen and the wall show the pause through `use-paused`.
 */
export function VmStateSurface() {
  const { t } = useTranslation();
  // Read so the entries re-register when a pause changes their state.
  const paused = usePausedIds();

  commands.useRegister(
    [
      {
        id: "device.pause",
        group: "device",
        scope: "device",
        icon: "pause",
        order: 12,
        title: t("vmstate.commands.pause"),
        keywords: ["freeze", "suspend", "halt", "cpu", "sleep"],
        enabled: (ctx) =>
          ctx.device?.status === "running" && !isPaused(ctx.device.id),
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          await pauseDevice(device);
        },
      },
      {
        id: "device.resume",
        group: "device",
        scope: "device",
        icon: "play",
        order: 13,
        title: t("vmstate.commands.resume"),
        keywords: ["continue", "unpause", "unfreeze", "wake"],
        enabled: (ctx) =>
          ctx.device?.status === "running" && isPaused(ctx.device.id),
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          await resumeDevice(device);
        },
      },
    ],
    [t, paused],
  );
  return null;
}
