"use client";

import { useTranslation } from "react-i18next";

import { Screen } from "@/components/phone/screen";

/** The Apps tab: every Android app of the library, one tap from open. */
export function AppsHome() {
  const { t } = useTranslation();
  return (
    <Screen title={t("compat.title")}>
      <span />
    </Screen>
  );
}
