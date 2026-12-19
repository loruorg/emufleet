"use client";

import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";

import { Close, Restart } from "@/components/icons";
import { tagLabel } from "@/components/images/catalogue-model";
import { LiveBytes, LiveEta, LiveRate } from "@/components/images/gauges";
import {
  jobDrawing,
  PackageDrawing,
} from "@/components/images/package-drawing";
import {
  packageName,
  packageNote,
  parsePackage,
} from "@/components/images/package-name";
import { Pill, RoundButton } from "@/components/phone/screen";
import {
  cancelDownload,
  dismissDownload,
  type InstallJob,
  jobFraction,
  pauseDownload,
  startDownload,
  unpackFraction,
} from "@/hooks/download-store";
import { androidName } from "@/lib/android";
import { formatRate } from "@/lib/format";

/** `Android 16 · Google APIs` for an image, the readable name otherwise. */
export function packageTitle(pkg: string, t: TFunction): string {
  const parts = parsePackage(pkg);
  if (parts.kind === "system-image" && parts.api && parts.tag) {
    return `${androidName(parts.api)} · ${tagLabel(parts.tag, t)}`;
  }
  return packageName(pkg, t);
}

/** `API 36.1 · arm64-v8a` for an image, what it is otherwise. */
export function packageLine(pkg: string, t: TFunction): string {
  const parts = parsePackage(pkg);
  if (parts.kind === "system-image") return `API ${parts.api} · ${parts.abi}`;
  return packageNote(pkg, t);
}

/** The phase in words, with the measured share while it moves. */
export function jobStatus(job: InstallJob, t: TFunction): string {
  if (job.cancelling) return t("library.download.cancelling");
  if (job.outcome === "failed") return t("library.download.failed");
  if (job.outcome === "cancelled") return t("library.download.cancelled");
  if (job.outcome === "paused") return t("library.download.paused");
  if (job.outcome === "done") return t("library.download.done");
  if (job.phase === "queued") return t("library.download.queued");
  const fraction = jobFraction(job);
  if (job.phase === "download" && fraction !== null) {
    return t("library.download.downloadingShare", {
      percent: Math.floor(fraction * 100),
    });
  }
  const unpacked = unpackFraction(job);
  if (job.phase === "extract" && unpacked !== null) {
    return t("library.download.extractShare", {
      percent: Math.floor(unpacked * 100),
    });
  }
  return t(`library.download.${job.phase}`);
}

/**
 * One download: the package drawing on the left, the measured numbers on the
 * right. A finished or failed job holds its place in the list; a failure
 * keeps its reason and a retry until it is dismissed.
 */
export function DownloadRow({
  job,
  sdkPath,
}: {
  job: InstallJob;
  sdkPath: string | null;
}) {
  const { t } = useTranslation();
  const title = packageTitle(job.package, t);
  const fraction = jobFraction(job);
  const percent = fraction === null ? undefined : Math.floor(fraction * 100);
  const status = jobStatus(job, t);
  const moving =
    !job.terminal && (job.phase === "download" || job.phase === "extract");
  const retryable = job.outcome === "failed" || job.outcome === "cancelled";
  const paused = job.outcome === "paused";

  return (
    <div
      role="group"
      aria-label={title}
      className="group-row flex items-start gap-3 py-3 pr-2 pl-3"
    >
      <span
        role="progressbar"
        aria-label={t("library.download.progress", { name: title })}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent}
        aria-valuetext={status}
        className="grid size-14 shrink-0 place-items-center"
      >
        <PackageDrawing {...jobDrawing(job)} size={56} />
      </span>

      <div className="min-w-0 flex-1 pt-0.5">
        <p className="text-ink truncate text-base leading-5">{title}</p>
        <p className="font-data text-muted mt-0.5 truncate text-xs">
          {packageLine(job.package, t)}
        </p>
        <p className="mt-2 flex items-baseline justify-between gap-3 text-xs">
          <span key={job.phase} className="tick-in text-ink truncate">
            {status}
          </span>
          {job.bytes !== null || job.total !== null ? (
            <LiveBytes
              value={job.bytes ?? 0}
              total={job.total}
              className="shrink-0 text-right"
            />
          ) : null}
        </p>
        {moving ? (
          <p className="text-muted mt-0.5 flex justify-between gap-3 text-xs">
            <LiveRate value={job.rate} />
            <LiveEta ms={job.eta} suffix={t("library.download.left")} />
          </p>
        ) : null}
        {job.error || job.cancelError ? (
          <p className="text-ink mt-1.5 text-xs leading-relaxed break-words">
            {job.error ??
              t("library.download.cancelFailed", { error: job.cancelError })}
          </p>
        ) : null}
        {(retryable || paused) && sdkPath ? (
          <Pill
            size="sm"
            tone="soft"
            className="mt-2.5"
            onClick={() => void startDownload(job.package, sdkPath)}
          >
            <Restart className="size-4" />
            {paused
              ? t("library.download.resume")
              : t("library.download.retry")}
          </Pill>
        ) : null}
        {!job.terminal && job.phase === "download" && !job.cancelling ? (
          <Pill
            size="sm"
            tone="soft"
            className="mt-2.5"
            onClick={() => void pauseDownload(job.package)}
          >
            {t("library.download.pause")}
          </Pill>
        ) : null}
      </div>

      {paused ? (
        <RoundButton
          label={t("library.download.cancel", { name: title })}
          onClick={() => void cancelDownload(job.package)}
        >
          <Close className="size-4" />
        </RoundButton>
      ) : job.terminal ? (
        <RoundButton
          label={t("library.download.dismiss", { name: title })}
          onClick={() => dismissDownload(job.package)}
          className="text-muted"
        >
          <Close className="size-4" />
        </RoundButton>
      ) : (
        <RoundButton
          label={
            job.cancelling
              ? t("library.download.cancellingNamed", { name: title })
              : t("library.download.cancel", { name: title })
          }
          aria-busy={job.cancelling}
          disabled={job.cancelling}
          onClick={() => void cancelDownload(job.package)}
          className="disabled:opacity-(--disabled)"
        >
          <Close className="size-4" />
        </RoundButton>
      )}
    </div>
  );
}

/** Total size of what is downloading, for the section header. */
export function queueSummary(jobs: InstallJob[], t: TFunction): string | null {
  const active = jobs.filter((job) => !job.terminal);
  if (active.length === 0) return null;
  const rate = active.reduce((sum, job) => sum + (job.rate ?? 0), 0);
  return rate > 0
    ? t("library.downloads.activeRate", {
        count: active.length,
        rate: formatRate(rate),
      })
    : t("library.downloads.active", { count: active.length });
}
