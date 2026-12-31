"use client";

import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import type { SetupSubject } from "@/components/onboarding/store";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import type { CompatLicence } from "@/types/compat";
import type { LicenseStatus } from "@/types/sdk";

/** A command of the apps rejects with an object, the others with a text. */
function failureText(failure: unknown): string {
  return typeof failure === "object" && failure && "message" in failure
    ? String(failure.message)
    : String(failure);
}

type Text = Pick<LicenseStatus, "id" | "text">;

/** The licence texts for what each setup downloads. */
function readLicences(subject: SetupSubject): Promise<Text[]> {
  return subject === "apps"
    ? invoke<CompatLicence>("compat_licence").then((licence) => [licence])
    : invoke<LicenseStatus[]>("setup_licenses_cmd");
}

/** Google's SDK licence texts for what setup installs, in a sheet. */
export function LicenceSheet({
  subject,
  open,
  onOpenChange,
}: {
  subject: SetupSubject;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const { t } = useTranslation();
  const [licences, setLicences] = useState<Text[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open || licences) return;
    let current = true;
    setError(null);
    readLicences(subject)
      .then((rows) => {
        if (current) setLicences(rows);
      })
      .catch((failure: unknown) => {
        if (current) setError(failureText(failure));
      });
    return () => {
      current = false;
    };
  }, [subject, open, licences]);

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
