"use client";

/**
 * The settings tab: what this machine can do, how the app looks, what the
 * fleet does by default, the routes devices send their traffic through,
 * where things are kept, and what this build is.
 *
 * The host comes first because it is the answer to "why is my emulator so
 * slow", and a settings screen that opens on preferences buries the only thing
 * on it that can save a user an afternoon.
 */

import { useEffect, useMemo } from "react";
import { useTranslation } from "react-i18next";

import { Screen } from "@/components/phone/screen";
import { RoutesEntry } from "@/components/routes/entry";
import { AboutGroup } from "@/components/settings/about";
import {
  FleetDefaultsGroup,
  ResetGroup,
} from "@/components/settings/app-preferences";
import { AppearanceGroup } from "@/components/settings/appearance";
import { HostGroup, usePublishHost } from "@/components/settings/host-report";
import {
  takeHostReportRequest,
  useHostReportRequest,
} from "@/components/settings/signals";
import { StorageGroup } from "@/components/settings/storage";
import { useShell } from "@/components/shell/shell-context";
import { useHost } from "@/hooks/use-host";

export function SettingsPane() {
  const { t } = useTranslation();
  const { sdk, tab, push } = useShell();
  const { report, loading, refresh } = useHost(sdk?.sdk_path ?? null);
  const host = useMemo(
    () => ({ report, loading, refresh }),
    [report, loading, refresh],
  );
  usePublishHost(host);

  // "Check hardware acceleration" in the palette lands on the full report.
  // The request waits until this tab is the active one, so the push goes on
  // the settings stack and not on the tab the palette was opened from.
  const requested = useHostReportRequest();
  useEffect(() => {
    if (requested && tab === "settings" && takeHostReportRequest()) {
      push("settings.host");
    }
  }, [requested, tab, push]);

  return (
    <Screen title={t("shell.panes.settings")}>
      <HostGroup resource={host} />
      <AppearanceGroup />
      <FleetDefaultsGroup />
      <RoutesEntry />
      <StorageGroup />
      <AboutGroup />
      <ResetGroup />
    </Screen>
  );
}
