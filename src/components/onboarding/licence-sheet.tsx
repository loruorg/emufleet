"use client";

import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { messageOf } from "@/hooks/use-fleet";
import type { LicenseStatus } from "@/types/sdk";

/** Google's SDK licence texts for what setup installs, in a sheet. */
export function LicenceSheet({
  open,
  onOpenChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const { t } = useTranslation();
  const [licences, setLicences] = useState<LicenseStatus[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open || licences) return;
    let current = true;
    invoke<LicenseStatus[]>("setup_licenses_cmd")
      .then((rows) => {
        if (current) setLicences(rows);
      })
      .catch((failure: unknown) => {
        if (current) setError(messageOf(failure));
      });
    return () => {
      current = false;
    };
  }, [open, licences]);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="gap-3">
        <DialogHeader>
          <DialogTitle>{t("onboarding.licenceTitle")}</DialogTitle>
          <DialogDescription>{t("setup.licencesSubtitle")}</DialogDescription>
        </DialogHeader>
        <div className="max-h-[55vh] overflow-y-auto">
          {error ? (
            <p className="text-muted text-sm">
              {t("onboarding.licenceFailed", { error })}
            </p>
          ) : licences === null ? (
            <p className="text-muted text-sm">
              {t("onboarding.licenceLoading")}
            </p>
          ) : (
            licences.map((licence) => (
              <pre
                key={licence.id}
                className="font-data text-ink py-2 text-[0.6875rem] leading-relaxed whitespace-pre-wrap"
              >
                {licence.text}
              </pre>
            ))
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}
