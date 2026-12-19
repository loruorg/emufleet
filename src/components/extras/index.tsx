"use client";

import { useTranslation } from "react-i18next";

import { commands } from "@/components/command-palette/registry";
import { askLink, OpenLinkHost } from "@/components/extras/open-link";
import { shakeDevice } from "@/components/extras/shake";
import { statusItems } from "@/components/shell/shell-context";
import { isPaused, usePausedIds } from "@/hooks/use-paused";
import type { Device } from "@/types/device";

function live(device: Device | null): device is Device {
  return device?.status === "running" && !isPaused(device.id);
}

/**
 * Shake and Open link in the command palette, and the host of the Open link
 * dialog. The Shake row is in the sensors section, the cameras are in the
 * hardware section, and dropped photos go through the drop host.
 */
export function ExtrasSurface() {
  const { t } = useTranslation();
  const paused = usePausedIds();

  statusItems.useRegister(
    [{ id: "extras.link", order: 90, render: () => <OpenLinkHost /> }],
    [],
  );

  commands.useRegister(
    [
      {
        id: "device.shake",
        group: "device",
        scope: "device",
        icon: "shake",
        order: 50,
        title: t("extras.shake.command"),
        keywords: ["accelerometer", "sensor", "motion", "undo"],
        enabled: (ctx) => live(ctx.device),
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          await shakeDevice(device);
        },
      },
      {
        id: "device.openLink",
        group: "device",
        scope: "device",
        icon: "link",
        order: 51,
        title: t("extras.link.command"),
        keywords: ["url", "deep link", "intent", "browser", "uri"],
        enabled: (ctx) => live(ctx.device),
        run: (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          askLink(device);
        },
      },
    ],
    [t, paused],
  );
  return null;
}
