"use client";

import { useEffect } from "react";
import { useTranslation } from "react-i18next";

import { useShell } from "@/components/shell/shell-context";
import {
  syncInstallLimit,
  totalsOf,
  useDownloads,
} from "@/hooks/download-store";
import { useAppSettings } from "@/hooks/use-settings";
import { formatPercent } from "@/lib/format";

const R = 11;
const C = 2 * Math.PI * R;

/**
 * Every download in one ring: the arc is the share of known bytes moved, the
 * number is how many packages are still in flight. While no size is known the
 * ring turns as a dashed arc, because a guessed fill would lie. Renders
 * nothing when the queue is idle.
 *
 * The ring lives in the status bar for the life of the window, so it also
 * sends the "Downloads at once" preference to the installer.
 */
export function DownloadRing() {
  const { t } = useTranslation();
  const { setPane } = useShell();
  const { jobs } = useDownloads();
  const { downloads } = useAppSettings();
  useEffect(() => syncInstallLimit(downloads), [downloads]);
  const totals = totalsOf(jobs);
  const count = totals.active.length;
  if (count === 0) return null;
  const fraction = totals.fraction;
  const label =
    fraction === null
      ? t("phone.downloads.unknown", { count })
      : t("phone.downloads.known", {
          count,
          percent: formatPercent(fraction),
        });

  return (
    <button
      type="button"
      onClick={() => setPane("images")}
      aria-label={label}
      title={label}
      className="pill text-ink hover:bg-raised relative grid size-8 place-items-center rounded-full"
    >
      <svg viewBox="0 0 28 28" className="size-7 -rotate-90" aria-hidden="true">
        <circle
          cx="14"
          cy="14"
          r={R}
          fill="none"
          stroke="var(--track)"
          strokeWidth="2.5"
        />
        {fraction === null ? (
          <circle
            cx="14"
            cy="14"
            r={R}
            fill="none"
            stroke="currentColor"
            strokeWidth="2.5"
            strokeLinecap="round"
            strokeDasharray={`${C * 0.22} ${C * 0.78}`}
            className="sec-ring-spin origin-center"
          />
        ) : (
          <circle
            cx="14"
            cy="14"
            r={R}
            fill="none"
            stroke="currentColor"
            strokeWidth="2.5"
            strokeLinecap="round"
            strokeDasharray={C}
            strokeDashoffset={C * (1 - fraction)}
            className="sec-ring-arc"
          />
        )}
      </svg>
      <span className="font-data absolute text-[0.625rem] leading-none">
        {count}
      </span>
    </button>
  );
}
