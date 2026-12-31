"use client";

import { useState } from "react";
import { useTranslation } from "react-i18next";

import { LicenceSheet } from "@/components/onboarding/licence-sheet";
import { useCompatStatus } from "@/hooks/use-compat";
import { formatBytes } from "@/lib/format";
import { cn } from "@/lib/utils";

/**
 * What the first app brings along, wherever an app can be added: a drop starts
 * the download at once, so its size and Google's license are read before it.
 * Nothing once the Android files are here.
 */
export function FirstAppNote({ className }: { className?: string }) {
  const { t } = useTranslation();
  const status = useCompatStatus();
  const [reading, setReading] = useState(false);
  if (!status || status.ready || !status.supported) return null;

  return (
    <p className={cn("text-muted text-center text-xs text-pretty", className)}>
      {status.downloadBytes
        ? t("compat.first.size", { size: formatBytes(status.downloadBytes) })
        : t("compat.first.noSize")}{" "}
      {t("onboarding.licence")}{" "}
      <button
        type="button"
        onClick={() => setReading(true)}
        className="text-ink underline underline-offset-2"
      >
        {t("onboarding.readLicence")}
      </button>
      <LicenceSheet subject="apps" open={reading} onOpenChange={setReading} />
    </p>
  );
}
