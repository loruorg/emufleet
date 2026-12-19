"use client";

import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";

import {
  type CommandEntry,
  commands,
} from "@/components/command-palette/registry";
import {
  beginRecording,
  playOn,
  saveRecording,
} from "@/components/macros/actions";
import { MacrosBody, MacrosSummary } from "@/components/macros/section";
import { useShortcuts } from "@/components/macros/shortcuts";
import { stopMacro, useMacros } from "@/components/macros/store";
import {
  inspectorSections,
  SECTION_BAND,
  statusItems,
  useShell,
} from "@/components/shell/shell-context";
import { readDevices } from "@/hooks/use-devices";
import { isActiveStatus } from "@/lib/device-status";

/**
 * Macros: a device section, palette commands to record, play and stop, and
 * the shortcut of each macro on the focused device.
 */
export function MacrosSurface() {
  const { t } = useTranslation();

  inspectorSections.useRegister(
    [
      {
        id: "macros",
        order: SECTION_BAND.ops + 6,
        title: t("macros.title"),
        summary: (device) => <MacrosSummary device={device} t={t} />,
        render: (device) => <MacrosBody device={device} t={t} />,
      },
    ],
    [t],
  );

  // The shortcut host is a status item: it renders inside the shell, where
  // the focused device is known, and draws nothing.
  statusItems.useRegister(
    [{ id: "macros.keys", order: 31, render: () => <ShortcutHost /> }],
    [],
  );

  useMacroCommands(t);
  return null;
}

function ShortcutHost() {
  const shell = useShell();
  useShortcuts(() => shell.selectedId);
  return null;
}

function useMacroCommands(t: TFunction) {
  const { macros, recordings, plays } = useMacros();
  const anyPlaying = Object.values(plays).some(
    (play) => play.state === "playing",
  );

  commands.useRegister(
    [
      {
        id: "macros.record",
        group: "device",
        scope: "device",
        icon: "record",
        order: 60,
        title: t("macros.palette.record"),
        keywords: ["macro", "record", "automate"],
        enabled: (ctx) =>
          ctx.device?.status === "running" && !recordings[ctx.device.id],
        run: async (ctx) => {
          if (!ctx.device) return;
          ctx.close();
          await beginRecording(ctx.device.id, t);
        },
      },
      {
        id: "macros.recordStop",
        group: "device",
        scope: "device",
        icon: "stop",
        order: 61,
        title: t("macros.palette.recordStop"),
        keywords: ["macro", "recording", "save"],
        enabled: (ctx) => Boolean(ctx.device && recordings[ctx.device.id]),
        run: async (ctx) => {
          if (!ctx.device) return;
          ctx.close();
          await saveRecording(ctx.device.id, t);
        },
      },
      {
        id: "macros.stop",
        group: "fleet",
        icon: "stop",
        order: 62,
        title: t("macros.palette.stop"),
        keywords: ["macro", "playback", "halt"],
        enabled: () => anyPlaying,
        run: async (ctx) => {
          ctx.close();
          await stopMacro(null, t("macros.errors.stop"));
        },
      },
      ...macros.map<CommandEntry>((macro, index) => ({
        id: `macros.play.${macro.id}`,
        group: "device",
        scope: "device",
        icon: "play",
        order: 63 + index / 1000,
        title: t("macros.palette.play", { name: macro.name }),
        keywords: ["macro", "play", "run", macro.shortcut ?? ""],
        hint: () => macro.shortcut,
        enabled: (ctx) =>
          macro.steps.length > 0 &&
          ctx.devices.some((device) => device.status === "running"),
        run: async (ctx) => {
          ctx.close();
          const running = new Set(
            readDevices()
              .filter((device) => isActiveStatus(device.status))
              .map((device) => device.id),
          );
          await playOn(
            macro,
            ctx.devices
              .map((device) => device.id)
              .filter((id) => running.has(id)),
            t,
          );
        },
      })),
    ],
    [t, macros, recordings, anyPlaying],
  );
}
