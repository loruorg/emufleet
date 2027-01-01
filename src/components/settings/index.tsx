"use client";

/** The settings tab, and the screens of the licence and the notices. */

import { useTranslation } from "react-i18next";

import { LicenceScreen, NoticesScreen } from "@/components/settings/about";
import { SettingsPane } from "@/components/settings/settings-pane";
import { panes, screens } from "@/components/shell/shell-context";

export function SettingsSurface() {
  const { t } = useTranslation();

  panes.useRegister(
    [{ id: "settings", order: 900, render: () => <SettingsPane /> }],
    [],
  );

  screens.useRegister(
    [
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

  return null;
}
