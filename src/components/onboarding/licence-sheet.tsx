"use client";

import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { readCompatLicence } from "@/hooks/use-compat";
import { messageOf } from "@/lib/message";

/** Google's licence for the Android files that setup downloads, in a sheet. */
export function LicenceSheet({
  open,
  onOpenChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const { t } = useTranslation();
  const [text, setText] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open || text !== null) return;
    let current = true;
    setError(null);
    readCompatLicence()
      .then((licence) => {
        if (current) setText(licence.text);
      })
      .catch((failure: unknown) => {
        if (current) setError(messageOf(failure));
      });
    return () => {
      current = false;
    };
  }, [open, text]);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="gap-3">
        <DialogHeader>
          <DialogTitle>{t("onboarding.licenceTitle")}</DialogTitle>
          <DialogDescription>{t("onboarding.licenceBody")}</DialogDescription>
        </DialogHeader>
        <div className="max-h-[55vh] overflow-y-auto">
          {text === null ? (
            <p className="text-muted text-sm">
              {error
                ? t("onboarding.licenceFailed", { error })
                : t("onboarding.licenceLoading")}
            </p>
          ) : (
            <pre className="font-data text-ink py-2 text-[0.6875rem] leading-relaxed whitespace-pre-wrap">
              {text}
            </pre>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}
