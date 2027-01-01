"use client";

import { useTranslation } from "react-i18next";

import { AddArea } from "@/components/compat/add-area";
import { Screen } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";

/** The Add tab: a new app. */
export function AddHome() {
  const { t } = useTranslation();
  const { setPane } = useShell();
  return (
    <Screen title={t("compat.add.pane")}>
      <div className="px-4 pb-8">
        <AddArea onAdd={() => setPane("apps")} />
      </div>
    </Screen>
  );
}
