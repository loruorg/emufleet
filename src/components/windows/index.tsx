"use client";

import { useTranslation } from "react-i18next";

import { commands } from "@/components/command-palette/registry";
import { openDeviceWindow, openFleetWindow } from "@/lib/windows";

/** The palette entries that open a device, or the wall, in its own window. */
export function WindowsSurface() {
  const { t } = useTranslation();

  commands.useRegister(
    [
      {
        id: "windows.device",
        group: "device",
        scope: "device",
        icon: "window",
        order: 12,
        title: t("windows.commands.openDevice"),
        keywords: ["window", "separate", "detach", "pop out", "launch"],
        run: (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          const stopped =
            device.status === "stopped" || device.status === "error";
          void openDeviceWindow(device.id, stopped);
        },
      },
      {
        id: "windows.fleet",
        group: "view",
        icon: "window",
        order: 35,
        title: t("windows.commands.openFleet"),
        keywords: ["window", "wall", "grid", "fleet", "all", "screens"],
        run: (ctx) => {
          ctx.close();
          void openFleetWindow();
        },
      },
    ],
    [t],
  );

  return null;
}
