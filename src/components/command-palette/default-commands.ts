"use client";

import type { TFunction } from "i18next";
import { commands } from "@/components/command-palette/registry";
import { switchTheme } from "@/components/settings/theme-reveal";
import { useShell } from "@/components/shell/shell-context";
import { useTheme } from "@/components/theme-provider";
import { useDeviceActions } from "@/hooks/use-fleet";
import { isActiveStatus } from "@/lib/device-status";
import { serialFor } from "@/lib/format";

/**
 * The commands the shell itself owns.
 *
 * A theme command spreads the new theme from the search button, where the
 * palette came from, as the Appearance picker does from its own control.
 *
 * Start and Stop go through the device actions every surface shares, so a
 * device that another surface is starting or stopping cannot get the same
 * command again from here.
 *
 * Everything device-specific beyond start and stop belongs to the surface that
 * implements it — a surface registers its own entries and they appear here
 * with no edit to this file.
 */
export function useDefaultCommands(t: TFunction) {
  const shell = useShell();
  const { setTheme } = useTheme();
  const { busy, start, stop } = useDeviceActions(shell.refresh);

  commands.useRegister(
    [
      {
        id: "device.start",
        group: "device",
        scope: "device",
        icon: "play",
        order: 10,
        title: t("palette.commands.start"),
        keywords: ["boot", "launch", "run", "emulator"],
        hint: (ctx) => (ctx.device ? serialFor(ctx.device.port) : null),
        enabled: (ctx) =>
          ctx.device !== null &&
          !busy.has(ctx.device.id) &&
          (ctx.device.status === "stopped" || ctx.device.status === "error"),
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          await start(device);
        },
      },
      {
        id: "device.stop",
        group: "device",
        scope: "device",
        icon: "stop",
        order: 11,
        title: t("palette.commands.stop"),
        keywords: ["kill", "shutdown", "halt"],
        hint: (ctx) => (ctx.device ? serialFor(ctx.device.port) : null),
        enabled: (ctx) =>
          ctx.device !== null &&
          !busy.has(ctx.device.id) &&
          ctx.device.status !== "stopping" &&
          isActiveStatus(ctx.device.status),
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          await stop(device);
        },
      },
      {
        id: "fleet.refresh",
        group: "fleet",
        icon: "restart",
        order: 20,
        title: t("palette.commands.refresh"),
        keywords: ["reload", "poll", "status", "sync"],
        hint: (ctx) => String(ctx.allDevices.length),
        run: async (ctx) => {
          ctx.close();
          await ctx.refresh();
        },
      },
      {
        id: "fleet.clearSelection",
        group: "fleet",
        order: 21,
        title: t("palette.commands.clearSelection"),
        keywords: ["deselect", "none"],
        enabled: (ctx) => ctx.device !== null,
        run: (ctx) => {
          ctx.select(null);
          ctx.close();
        },
      },
      {
        id: "view.fleet",
        group: "view",
        icon: "fleet",
        order: 30,
        title: t("palette.commands.viewFleet"),
        keywords: ["devices", "roster", "canvas"],
        run: (ctx) => {
          ctx.setPane("fleet");
          ctx.close();
        },
      },
      {
        id: "view.settings",
        group: "view",
        icon: "settings",
        order: 31,
        title: t("palette.commands.viewSettings"),
        keywords: ["preferences", "sdk", "path"],
        run: (ctx) => {
          ctx.setPane("settings");
          ctx.close();
        },
      },
      {
        id: "view.inspector",
        group: "view",
        order: 32,
        title: shell.inspectorOpen
          ? t("palette.commands.hideInspector")
          : t("palette.commands.showInspector"),
        keywords: ["panel", "detail", "sidebar"],
        run: (ctx) => {
          shell.setInspectorOpen(!shell.inspectorOpen);
          ctx.close();
        },
      },
      {
        id: "system.themeDark",
        group: "system",
        order: 40,
        title: t("palette.commands.themeDark"),
        keywords: ["appearance", "night"],
        run: (ctx) => {
          ctx.close();
          switchTheme("dark", setTheme);
        },
      },
      {
        id: "system.themeLight",
        group: "system",
        order: 41,
        title: t("palette.commands.themeLight"),
        keywords: ["appearance", "day", "paper"],
        run: (ctx) => {
          ctx.close();
          switchTheme("light", setTheme);
        },
      },
      {
        id: "system.themeSystem",
        group: "system",
        order: 42,
        title: t("palette.commands.themeSystem"),
        keywords: ["appearance", "auto"],
        run: (ctx) => {
          ctx.close();
          switchTheme("system", setTheme);
        },
      },
    ],
    [
      t,
      shell.inspectorOpen,
      shell.setInspectorOpen,
      setTheme,
      busy,
      start,
      stop,
    ],
  );
}
