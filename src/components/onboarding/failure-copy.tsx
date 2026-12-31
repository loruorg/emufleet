"use client";

import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { useState } from "react";
import { useTranslation } from "react-i18next";

import { formatBytes } from "@/lib/format";
import type { FailureKind, SetupFailure } from "@/types/setup";

/** The kinds the screen has a fix for; the rest read as `other`. */
const KNOWN: readonly FailureKind[] = [
  "no_acceleration",
  "unsupported_host",
  "disk_space",
  "network",
  "download",
  "device",
];

export function fixKind(failure: SetupFailure): FailureKind {
  return KNOWN.includes(failure.kind) ? failure.kind : "other";
}

/** The failures a fresh check of the host can clear, with no download. */
export function hostKind(kind: FailureKind): boolean {
  return (
    kind === "no_acceleration" ||
    kind === "unsupported_host" ||
    kind === "disk_space"
  );
}

function platform(): "mac" | "windows" | "linux" {
  if (typeof navigator === "undefined") return "linux";
  const agent = navigator.userAgent;
  if (/Mac/i.test(agent)) return "mac";
  if (/Windows/i.test(agent)) return "windows";
  return "linux";
}

/**
 * What stopped setup and how to fix it: a title, the steps for this
 * computer, and the backend's own sentence under Details.
 */
export function FailureCopy({
  failure,
  stoppedAt,
}: {
  failure: SetupFailure;
  /** For a broken download: the bytes it had, and its size. */
  stoppedAt: { done: number; total: number } | null;
}) {
  const { t } = useTranslation();
  const kind = fixKind(failure);

  let body: string;
  let hint: string | null = null;
  switch (kind) {
    case "no_acceleration":
      body = t(`onboarding.fix.no_acceleration.${platform()}`);
      break;
    case "disk_space":
      body =
        failure.needed_bytes !== null && failure.free_bytes !== null
          ? t("onboarding.fix.disk_space.body", {
              needed: formatBytes(failure.needed_bytes),
              free: formatBytes(failure.free_bytes),
            })
          : t("onboarding.fix.disk_space.bodyUnknown");
      hint = t("onboarding.fix.disk_space.hint");
      break;
    case "network":
      body = t("onboarding.fix.network.body");
      hint = t("onboarding.fix.network.hint");
      break;
    case "download":
      body = stoppedAt
        ? t("onboarding.fix.download.bodyBytes", {
            done: formatBytes(stoppedAt.done),
            total: formatBytes(stoppedAt.total),
          })
        : t("onboarding.fix.download.body");
      hint = t("onboarding.fix.download.hint");
      break;
    default:
      body = t(`onboarding.fix.${kind}.body`);
  }

  return (
    <FixCopy
      title={t(`onboarding.fix.${kind}.title`)}
      body={body}
      hint={hint}
      detail={failure.message}
    />
  );
}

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
