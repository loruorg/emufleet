"use client";

import { useTranslation } from "react-i18next";

import { ReopenBar } from "@/components/compat/reopen-bar";
import { isOpen, usePhoneApps } from "@/components/phones/use-phone-apps";
import { reopenApp } from "@/hooks/use-compat";
import type { Phone } from "@/types/phones";

/**
 * A value waits for the next start of the apps that are open. What reaches them
 * at once shows nothing.
 */
export function ReopenLine({ phone }: { phone: Phone }) {
  const { t } = useTranslation();
  const waiting = usePhoneApps(phone.id).filter(
    (app) => isOpen(app) && app.needsRestart,
  );
  if (phone.waiting.length === 0 || waiting.length === 0) return null;
  return (
    <ReopenBar
      text={t("phones.waits", {
        count: waiting.length,
        name: waiting[0].name,
      })}
      onReopen={() => {
        for (const app of waiting) void reopenApp(app.id);
      }}
    />
  );
}
