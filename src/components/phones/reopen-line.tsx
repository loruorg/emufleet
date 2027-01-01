"use client";

import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { ReopenBar } from "@/components/compat/reopen-bar";
import { isOpen, usePhoneApps } from "@/components/phones/use-phone-apps";
import { reopenApp } from "@/hooks/use-compat";
import type { Phone } from "@/types/phones";

/** A value on its way to an open app counts as waiting until it is there. */
const ON_ITS_WAY_MS = 900;

/** True once it has been true for a while, and false at once. */
function useSteady(value: boolean): boolean {
  const [steady, setSteady] = useState(false);
  useEffect(() => {
    if (!value) {
      setSteady(false);
      return;
    }
    const timer = window.setTimeout(() => setSteady(true), ON_ITS_WAY_MS);
    return () => window.clearTimeout(timer);
  }, [value]);
  return steady;
}

/**
 * Something waits for the next start of the apps that are open. What reaches
 * them at once shows nothing.
 */
export function ReopenLine({ phone }: { phone: Phone }) {
  const { t } = useTranslation();
  const waiting = usePhoneApps(phone.id).filter(
    (app) => isOpen(app) && app.needsRestart,
  );
  const isWaiting = useSteady(waiting.length > 0);
  if (!isWaiting || waiting.length === 0) return null;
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
