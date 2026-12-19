"use client";

/**
 * Settings > About: check for updates now, and whether the launch check runs.
 */

import { useTranslation } from "react-i18next";

import { Row, Switch } from "@/components/phone/screen";
import { Note, SettingRow } from "@/components/settings/primitives";
import { fraction, updateOf } from "@/components/updater/model";
import {
  checkForUpdates,
  downloadUpdate,
  openReleasePage,
  restartToUpdate,
  useUpdater,
} from "@/components/updater/store";
import { setAppSetting, useAppSettings } from "@/hooks/use-settings";

export function UpdateRows() {
  const { t } = useTranslation();
  const settings = useAppSettings();
  const { state } = useUpdater();
  const update = updateOf(state);

  const detail = (() => {
    switch (state.phase) {
      case "checking":
        return t("updater.about.checking");
      case "current":
        return t("updater.about.current");
      case "failed":
        return state.step === "check" ? t("updater.about.failed") : undefined;
      case "downloading": {
        const share = fraction(state.progress);
        return share === null
          ? undefined
          : t("updater.progress", { percent: Math.round(share * 100) });
      }
      default:
        return update
          ? t("updater.about.available", { version: update.version })
          : undefined;
    }
  })();

  // The row takes the next step, so it never offers a check that would only
  // find the same version again.
  const press = () => {
    if (!update || state.phase === "failed") {
      void checkForUpdates(false);
    } else if (update.install.kind === "manual") {
      openReleasePage(update.version);
    } else if (state.phase === "available") {
      void downloadUpdate();
    } else if (state.phase === "ready") {
      void restartToUpdate();
    }
  };

  const label = (() => {
    if (!update || state.phase === "failed") return t("updater.about.check");
    if (update.install.kind === "manual") return t("updater.releasePage");
    if (state.phase === "ready" || state.phase === "restarting") {
      return t("updater.restart");
    }
    return t("updater.download");
  })();

  return (
    <>
      <Row
        label={label}
        detail={detail}
        disabled={
          state.phase === "checking" ||
          state.phase === "downloading" ||
          state.phase === "restarting"
        }
        onPress={press}
      />
      <SettingRow
        label={t("updater.about.automatic")}
        note={<Note>{t("updater.about.automaticNote")}</Note>}
      >
        <div>
          <Switch
            checked={settings.checkForUpdates}
            onChange={(next) => setAppSetting("checkForUpdates", next)}
            label={t("updater.about.automatic")}
          />
        </div>
      </SettingRow>
    </>
  );
}
