"use client";

import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { useState } from "react";
import { useTranslation } from "react-i18next";

/** What stopped setup, how to fix it, and the backend's own words for a report. */
export function FixCopy({
  title,
  body,
  hint,
  detail,
}: {
  title: string;
  body: string;
  hint: string | null;
  detail: string | null;
}) {
  const { t } = useTranslation();
  const [copied, setCopied] = useState(false);
  return (
    <div role="alert" className="flex flex-col gap-2">
      <h2 className="font-display text-ink text-[1.375rem] leading-7 uppercase">
        {title}
      </h2>
      <p className="text-ink text-sm text-pretty">{body}</p>
      {hint ? <p className="text-muted text-sm text-pretty">{hint}</p> : null}
      {detail ? (
        <details className="fix-details text-muted mt-1 text-xs">
          <summary className="hover:text-ink w-fit cursor-pointer">
            {t("onboarding.fix.details")}
          </summary>
          <p className="font-data mt-2 text-[0.6875rem] leading-relaxed break-words whitespace-pre-line">
            {detail}
          </p>
          <button
            type="button"
            className="text-ink mt-2 underline underline-offset-2"
            onClick={() => {
              void writeText(detail)
                .then(() => setCopied(true))
                .catch(() => undefined);
            }}
          >
            {copied ? t("onboarding.fix.copied") : t("onboarding.fix.copy")}
          </button>
        </details>
      ) : null}
    </div>
  );
}
