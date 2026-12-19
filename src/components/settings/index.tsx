"use client";

/**
 * Everything this surface adds to the shell, in one call.
 *
 * It registers through the same registries any other surface uses, so mounting
 * it is a single hook call and nothing here has to be wired into a shell file:
 *
 * - the `settings` tab root (host, appearance, fleet defaults, routes, storage,
 *   about), which REPLACES the shell's placeholder because the registry keys
 *   on id, and draws its own `<Screen>`;
 * - three pushable screens: the full host report, the licence and the
 *   third-party notices;
 * - four device sections, shown on the device screen;
 * - five palette commands.
 */

import { useTranslation } from "react-i18next";
import { LicenceScreen, NoticesScreen } from "@/components/settings/about";
import { useSettingsCommands } from "@/components/settings/commands";
import { useDeviceSettingsSection } from "@/components/settings/device-section";
import { HostReportScreen } from "@/components/settings/host-report";
import { useNetworkSections } from "@/components/settings/network-section";
import { usePropertiesSection } from "@/components/settings/properties-section";
import { SettingsPane } from "@/components/settings/settings-pane";
import { panes, screens } from "@/components/shell/shell-context";

export function SettingsSurface() {
  useSettingsSurface();
  return null;
}

/** The registrations themselves, for a host that would rather call a hook. */
export function useSettingsSurface() {
  const { t } = useTranslation();

  panes.useRegister(
    [
      {
        id: "settings",
        order: 900,
        footer: true,
        icon: "settings",
        label: t("shell.panes.settings"),
        screen: true,
        render: () => <SettingsPane />,
      },
    ],
    [t],
  );

  screens.useRegister(
    [
      {
        id: "settings.host",
        title: () => t("settings.host.title"),
        render: () => <HostReportScreen />,
      },
      {
        id: "settings.licence",
        title: () => t("settings.about.licence"),
        render: () => <LicenceScreen />,
      },
      {
        id: "settings.notices",
        title: () => t("settings.about.notices"),
        render: () => <NoticesScreen />,
      },
    ],
    [t],
  );

  useDeviceSettingsSection(t);
  useNetworkSections(t);
  usePropertiesSection(t);
  useSettingsCommands(t);
}
