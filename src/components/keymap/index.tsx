"use client";

import { useTranslation } from "react-i18next";

import { commands } from "@/components/command-palette/registry";
import { openEditor, toggleControls } from "@/components/keymap/store";
import { isMacPlatform } from "@/lib/format";

/** The palette entries for game controls, on the selected device. */
export function KeymapSurface() {
  const { t } = useTranslation();

  commands.useRegister(
    [
      {
        id: "keymap.toggle",
        group: "device",
        scope: "device",
        order: 14,
        title: t("keymap.commands.toggle"),
        keywords: ["keymap", "keyboard", "gamepad", "game", "controls", "play"],
        hint: () => (isMacPlatform() ? "⌘G" : "Ctrl+G"),
        enabled: (ctx) => ctx.device?.status === "running",
        run: (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          toggleControls(device.id);
          ctx.show("fleet", "device", { id: device.id });
        },
      },
      {
        id: "keymap.edit",
        group: "device",
        scope: "device",
        order: 15,
        title: t("keymap.commands.edit"),
        keywords: ["keymap", "keyboard", "gamepad", "game", "controls", "map"],
        enabled: (ctx) => ctx.device?.status === "running",
        run: (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          ctx.show("fleet", "device", { id: device.id });
          openEditor(device.id);
        },
      },
    ],
    [t],
  );
  return null;
}
