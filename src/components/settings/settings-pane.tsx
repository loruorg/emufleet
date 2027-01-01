"use client";

/** The settings tab: looks, routes, where things are kept, and this build. */

import { useTranslation } from "react-i18next";

import { Screen } from "@/components/phone/screen";
import { RoutesEntry } from "@/components/routes/entry";
import { AboutGroup } from "@/components/settings/about";
import { AppearanceGroup } from "@/components/settings/appearance";
import { StorageGroup } from "@/components/settings/storage";

export function SettingsPane() {
  const { t } = useTranslation();
  return (
    <Screen title={t("shell.panes.settings")}>
      <AppearanceGroup />
      <RoutesEntry />
      <StorageGroup />
      <AboutGroup />
    </Screen>
  );
}
