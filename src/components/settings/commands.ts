"use client";

/**
 * What this area contributes to the palette.
 *
 * Four entries, and each one finishes a job without a form: a settings
 * command is worth having only when it is faster than walking to the control.
 * Anything that needs typing stays in the inspector.
 *
 * Each one reports what the DEVICE said, including the refusals: `adb root`
 * on a Play Store image answers with an explanation, not an error, because
 * it is not a failure that a retry can fix. There is no clipboard sync entry:
 * this build has no client for the emulator's clipboard service, so it could
 * only fail.
 */

import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";

import { commands } from "@/components/command-palette/registry";
import { reasonOf } from "@/components/settings/errors";
import { focusHostReport } from "@/components/settings/signals";
import { askConfirm } from "@/components/shell/confirm";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import type {
  RootState,
  RootToggleReport,
  TimezoneChange,
} from "@/types/devsettings";
import type { LaunchPlan } from "@/types/nettools";

export function useSettingsCommands(t: TFunction) {
  commands.useRegister(
    [
      {
        id: "settings.host",
        group: "system",
        order: 44,
        icon: "settings",
        title: t("settings.commands.host"),
        keywords: [
          "acceleration",
          "hypervisor",
          "kvm",
          "whpx",
          "gpu",
          "renderer",
          "host",
          "slow",
        ],
        run: (ctx) => {
          ctx.setPane("settings");
          ctx.close();
          focusHostReport();
        },
      },
      {
        id: "settings.timezone",
        group: "device",
        scope: "device",
        order: 60,
        icon: "location",
        title: t("settings.commands.timezoneHost"),
        keywords: ["timezone", "clock", "tz", "time"],
        hint: () => Intl.DateTimeFormat().resolvedOptions().timeZone ?? null,
        enabled: (ctx) => ctx.device?.status === "running",
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          const timezone = Intl.DateTimeFormat().resolvedOptions().timeZone;
          ctx.close();
          try {
            const change = await invoke<TimezoneChange>("set_timezone", {
              id: device.id,
              timezone,
            });
            showSuccessToast(t("settings.device.timezoneSet"), change.message);
          } catch (reason) {
            showErrorToast(
              t("settings.device.timezoneFailed"),
              reasonOf(reason),
            );
          }
        },
      },
      {
        id: "settings.root",
        group: "device",
        scope: "device",
        order: 61,
        icon: "terminal",
        title: t("settings.commands.root"),
        keywords: ["root", "adbd", "su", "privileged"],
        enabled: (ctx) => ctx.device?.status === "running",
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          try {
            const state = await invoke<RootState>("root_status", {
              id: device.id,
            });
            // A production build refuses permanently. Saying so is the useful
            // answer; a retry would be a lie dressed as an action.
            if (state.permanentRefusal) {
              showErrorToast(
                t("settings.device.rootRefused"),
                state.explanation,
              );
              return;
            }
            const report = await invoke<RootToggleReport>("toggle_root", {
              id: device.id,
              enabled: !state.isRoot,
            });
            showSuccessToast(t("settings.device.root"), report.message);
          } catch (reason) {
            showErrorToast(t("settings.device.rootFailed"), reasonOf(reason));
          }
        },
      },
      {
        id: "settings.netReset",
        group: "device",
        scope: "device",
        order: 63,
        icon: "network",
        title: t("settings.commands.netReset"),
        keywords: ["proxy", "dns", "capture", "network", "reset"],
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          const confirmed = await askConfirm({
            title: t("settings.net.resetConfirm.titleNamed", {
              name: device.display_name,
            }),
            body: t("settings.net.resetConfirm.body"),
            action: t("settings.net.resetConfirm.action"),
            destructive: true,
          });
          if (!confirmed) return;
          try {
            const plan = await invoke<LaunchPlan>("reset_network_settings", {
              deviceId: device.id,
            });
            showSuccessToast(
              t("settings.net.resetDone"),
              plan.restartRequired
                ? t("settings.net.restartRequired")
                : undefined,
            );
          } catch (reason) {
            showErrorToast(t("settings.net.resetFailed"), reasonOf(reason));
          }
        },
      },
    ],
    [t],
  );
}
