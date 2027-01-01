"use client";

import type { TFunction } from "i18next";
import { commands } from "@/components/command-palette/registry";
import { switchTheme } from "@/components/settings/theme-reveal";
import { useTheme } from "@/components/theme-provider";

/**
 * The commands the shell itself owns.
 *
 * A theme command spreads the new theme from the search button, where the
 * palette came from, as the Appearance picker does from its own control.
 *
 * Everything else belongs to the surface that implements it, which registers
 * its own entries.
 */
export function useDefaultCommands(t: TFunction) {
  const { setTheme } = useTheme();

  commands.useRegister(
    [
      {
        id: "view.settings",
        group: "view",
        icon: "settings",
        order: 31,
        title: t("palette.commands.viewSettings"),
        keywords: ["preferences", "path"],
        run: (ctx) => {
          ctx.setPane("settings");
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
    [t, setTheme],
  );
}
