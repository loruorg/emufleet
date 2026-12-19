"use client";

import { useTranslation } from "react-i18next";

import { Check, Download, Restart } from "@/components/icons";
import { jobStatus } from "@/components/images/download-row";
import { LiveBytes, LiveEta, LiveRate } from "@/components/images/gauges";
import { useLedger } from "@/components/images/library-store";
import { licenceNeeded } from "@/components/images/licence-gate";
import { LIBRARY } from "@/components/images/view-state";
import { Pill } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import {
  cancelDownload,
  dismissDownload,
  pauseDownload,
  startDownload,
  useDownloads,
} from "@/hooks/download-store";
import { formatBytes } from "@/lib/format";
import { revisionLabel, type SystemImage } from "@/types/sdk";

/** `API 36.1 · arm64-v8a · 1.52 GB`: an image in one line of data. */
export function imageLine(image: SystemImage): string {
  return [
    `API ${image.api_level}`,
    image.abi,
    image.size_bytes === null ? null : formatBytes(image.size_bytes),
  ]
    .filter(Boolean)
    .join(" · ");
}

/**
 * The one thing to do with an image right now: download it, follow and
 * cancel its download, retry a failure, or update it. An installed, current
 * image has no action here and says so.
 */
export function ImageAction({
  image,
  sdkPath,
}: {
  image: SystemImage;
  sdkPath: string | null;
}) {
  const { t } = useTranslation();
  const { push } = useShell();
  const { byPackage } = useDownloads();
  const ledger = useLedger(sdkPath);
  const job = byPackage[image.package];
  const size = image.size_bytes === null ? null : formatBytes(image.size_bytes);
  // A download whose licence is not accepted opens the licence first.
  const licence = licenceNeeded(image.license_id, ledger);
  const start = () => {
    if (licence) push(LIBRARY.licence, { id: licence });
    else if (sdkPath) void startDownload(image.package, sdkPath);
  };

  if (job && !job.terminal) {
    return (
      <div aria-live="polite">
        <p className="flex items-baseline justify-between gap-3 text-sm">
          <span key={job.phase} className="tick-in text-ink">
            {jobStatus(job, t)}
          </span>
          {job.bytes !== null || job.total !== null ? (
            <LiveBytes
              value={job.bytes ?? 0}
              total={job.total}
              className="text-xs"
            />
          ) : null}
        </p>
        {job.phase === "download" || job.phase === "extract" ? (
          <p className="text-muted mt-0.5 flex justify-between gap-3 text-xs">
            <LiveRate value={job.rate} />
            <LiveEta ms={job.eta} suffix={t("library.download.left")} />
          </p>
        ) : null}
        <div className="mt-3 flex gap-2">
          {job.phase === "download" ? (
            <Pill
              tone="soft"
              size="lg"
              className="flex-1"
              disabled={job.cancelling}
              onClick={() => void pauseDownload(image.package)}
            >
              {t("library.download.pause")}
            </Pill>
          ) : null}
          <Pill
            tone="soft"
            size="lg"
            className="flex-1"
            disabled={job.cancelling}
            aria-busy={job.cancelling}
            onClick={() => void cancelDownload(image.package)}
          >
            {job.cancelling
              ? t("library.download.cancelling")
              : t("library.action.cancel")}
          </Pill>
        </div>
      </div>
    );
  }

  if (job?.outcome === "paused") {
    return (
      <div>
        <p className="flex items-baseline justify-between gap-3 text-sm">
          <span className="text-ink">{t("library.download.paused")}</span>
          {job.bytes !== null ? (
            <LiveBytes
              value={job.bytes}
              total={job.total}
              className="text-xs"
            />
          ) : null}
        </p>
        <div className="mt-3 flex gap-2">
          <Pill
            tone="solid"
            size="lg"
            className="flex-1"
            onClick={start}
            disabled={!sdkPath}
          >
            {t("library.download.resume")}
          </Pill>
          <Pill
            tone="ghost"
            size="lg"
            onClick={() => void cancelDownload(image.package)}
          >
            {t("library.action.cancel")}
          </Pill>
        </div>
      </div>
    );
  }

  if (job?.outcome === "failed") {
    return (
      <div>
        <p className="text-ink text-sm">{t("library.download.failed")}</p>
        {job.error ? (
          <p className="text-muted mt-1 text-xs leading-relaxed break-words">
            {job.error}
          </p>
        ) : null}
        <div className="mt-3 flex gap-2">
          <Pill
            tone="solid"
            size="lg"
            className="flex-1"
            onClick={start}
            disabled={!sdkPath}
          >
            <Restart className="size-5" />
            {t("library.download.retry")}
          </Pill>
          <Pill
            tone="ghost"
            size="lg"
            onClick={() => dismissDownload(image.package)}
          >
            {t("library.action.dismiss")}
          </Pill>
        </div>
      </div>
    );
  }

  if (image.installed && image.update_available && job?.outcome !== "done") {
    return (
      <Pill
        tone="solid"
        size="lg"
        className="w-full"
        onClick={start}
        disabled={!sdkPath}
      >
        <Download className="size-5" />
        {image.available_revision
          ? t("library.action.updateTo", {
              revision: revisionLabel(image.available_revision),
            })
          : t("library.action.update")}
      </Pill>
    );
  }

  if (image.installed || job?.outcome === "done") {
    return (
      <p className="text-ink flex items-center gap-2 text-sm">
        <Check className="size-4" />
        {t("library.action.installed")}
      </p>
    );
  }

  if (!image.installable_here) {
    return (
      <p className="text-muted text-sm">{t("library.action.unsupported")}</p>
    );
  }

  return (
    <Pill
      tone="solid"
      size="lg"
      className="w-full"
      onClick={start}
      disabled={!sdkPath}
    >
      <Download className="size-5" />
      {licence
        ? t("library.action.licenceFirst")
        : size
          ? t("library.action.downloadSize", { size })
          : t("library.action.download")}
    </Pill>
  );
}
