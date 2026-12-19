"use client";

import { useTranslation } from "react-i18next";

import { commands } from "@/components/command-palette/registry";
import { SyncGroupsScreen } from "@/components/fleet/sync-screen";
import { WallScreen } from "@/components/fleet/wall-screen";
import { screens } from "@/components/shell/shell-context";

/**
 * Work on many devices: the wall, the sync groups, and the palette entries
 * that select the whole fleet or open those screens.
 */
export function FleetSurface() {
  const { t } = useTranslation();

  screens.useRegister(
    [
      {
        id: "wall",
        title: () => t("fleet.wall"),
        render: () => <WallScreen />,
      },
      {
        id: "sync-groups",
        title: () => t("fleet.syncGroups"),
        render: () => <SyncGroupsScreen />,
      },
    ],
    [t],
  );

  commands.useRegister(
    [
      {
        id: "fleet.selectAll",
        group: "fleet",
        order: 22,
        title: t("fleet.commands.selectAll"),
        keywords: ["select", "all", "batch", "many"],
        hint: (ctx) => String(ctx.allDevices.length),
        enabled: (ctx) => ctx.allDevices.length > 0,
        run: (ctx) => {
          ctx.setSelection(ctx.allDevices.map((device) => device.id));
          ctx.close();
        },
      },
      {
        id: "fleet.wall",
        group: "view",
        icon: "fleet",
        order: 33,
        title: t("fleet.commands.wall"),
        keywords: ["grid", "tiles", "all", "screens"],
        run: (ctx) => {
          ctx.show("fleet", "wall");
          ctx.close();
        },
      },
      {
        id: "fleet.syncGroups",
        group: "view",
        order: 34,
        title: t("fleet.commands.syncGroups"),
        keywords: ["sync", "group", "mirror", "broadcast"],
        run: (ctx) => {
          ctx.show("fleet", "sync-groups");
          ctx.close();
        },
      },
    ],
    [t],
  );

  return null;
}
