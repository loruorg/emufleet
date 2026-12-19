"use client";

import { useTranslation } from "react-i18next";

import { Switch } from "@/components/phone/screen";
import { Note, SettingRow } from "@/components/settings/primitives";
import { setEcoMode, useEcoSettings } from "@/hooks/use-eco";

/** Eco mode for devices in the background. It takes effect at once. */
export function EcoModeControl() {
  const { t } = useTranslation();
  const settings = useEcoSettings();
  return (
    <SettingRow label={t("eco.mode")} note={<Note>{t("eco.modeNote")}</Note>}>
      <div>
        <Switch
          checked={settings.ecoMode}
          onChange={(next) => void setEcoMode(next)}
          label={t("eco.mode")}
        />
      </div>
    </SettingRow>
  );
}
