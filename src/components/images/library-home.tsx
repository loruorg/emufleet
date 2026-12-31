"use client";

import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Restart, Search } from "@/components/icons";
import {
  groupByVersion,
  recommendedImage,
  tagLabel,
  type VersionGroup,
  versionName,
} from "@/components/images/catalogue-model";
import {
  DownloadRow,
  packageTitle,
  queueSummary,
} from "@/components/images/download-row";
import {
  clearDownloadCache,
  downloadCache,
  reloadImages,
  useCatalogue,
  useHostAbi,
  useLedger,
  useRead,
} from "@/components/images/library-store";
import { installLocalImage } from "@/components/images/local-image";
import {
  type DrawingState,
  imageDrawing,
  PackageDrawing,
} from "@/components/images/package-drawing";
import { ToolsGroup } from "@/components/images/tools-group";
import {
  LIBRARY,
  takeLibraryRequest,
  useLibraryRequest,
} from "@/components/images/view-state";
import { openSetup } from "@/components/onboarding/store";
import {
  Group,
  Pill,
  RoundButton,
  Row,
  Screen,
} from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import {
  cancelAllDownloads,
  type DownloadEvent,
  type InstallJob,
} from "@/hooks/download-store";
import { useInstallQueue } from "@/hooks/use-images";
import { formatBytes } from "@/lib/format";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import { cn } from "@/lib/utils";
import type { SystemImage } from "@/types/sdk";

/** Stable versions shown before the rest fold away. */
const RECENT = 5;

/**
 * The library of Android versions: what is downloading, what is on this computer, and
 * every Android version there is to get, newest stable first.
 */
export function LibraryHome() {
  const { t } = useTranslation();
  const { sdk, pane, push } = useShell();
  const sdkPath = sdk?.ready ? sdk.sdk_path : null;
  const catalogue = useCatalogue(sdkPath);
  const ledger = useLedger(sdkPath);
  const hostAbi = useHostAbi();
  const [older, setOlder] = useState(false);

  const say = useCallback(
    (kind: DownloadEvent, pkg: string, error?: string) => {
      const name = packageTitle(pkg, t);
      if (kind === "finished") {
        showSuccessToast(t("library.toast.installed", { name }));
        return t("library.a11y.finished", { name });
      }
      if (kind === "failed") {
        showErrorToast(t("library.toast.failed", { name }), error);
        return t("library.a11y.failed", { name, error: error ?? "" });
      }
      if (kind === "cancelled") return t("library.a11y.cancelled", { name });
      if (kind === "paused") return t("library.a11y.paused", { name });
      return t("library.a11y.started", { name });
    },
    [t],
  );
  // Every list rereads itself when an install ends (`library-store`).
  const queue = useInstallQueue({ sdkPath, say });

  // A palette command or a device's image section asked for a screen here.
  const request = useLibraryRequest();
  useEffect(() => {
    if (!request || pane !== "images") return;
    takeLibraryRequest(request.at);
    push(request.screen, request.params);
  }, [request, pane, push]);

  const versions = useMemo(
    () => groupByVersion(catalogue.images),
    [catalogue.images],
  );
  const installed = versions.filter((group) => group.installed > 0);
  const stable = versions.filter((group) => !group.preview);
  const previews = versions.filter((group) => group.preview);
  const shownStable = older ? stable : stable.slice(0, RECENT);
  const installedCount = installed.reduce((sum, g) => sum + g.installed, 0);
  const installedBytes = installed.reduce((sum, g) => sum + g.bytes, 0);
  const ready = catalogue.state === "ready";

  const subtitle = !sdk
    ? t("library.home.readingSdk")
    : !sdk.ready
      ? t("library.home.noTools")
      : !ready
        ? t("library.home.reading")
        : installedCount === 0
          ? t("library.home.none")
          : t("library.home.summary", {
              count: installedCount,
              size: formatBytes(installedBytes),
            });

  return (
    <Screen
      title={t("library.title")}
      subtitle={subtitle}
      actions={
        sdkPath ? (
          <RoundButton
            label={t("library.home.reread")}
            onClick={() => void reloadImages()}
            disabled={catalogue.refreshing || catalogue.state === "loading"}
            aria-busy={catalogue.refreshing}
            className="disabled:opacity-(--disabled)"
          >
            <Restart
              className={cn(
                "size-5",
                catalogue.refreshing && "motion-safe:animate-spin",
              )}
            />
          </RoundButton>
        ) : null
      }
    >
      <p aria-live="polite" aria-atomic="true" className="sr-only">
        {queue.announcement?.text ?? ""}
      </p>

      {sdkPath ? (
        <div className="px-4 pb-5">
          <button
            type="button"
            onClick={() => push(LIBRARY.search)}
            className="bg-raised text-muted hover:text-ink flex h-10 w-full items-center gap-2 rounded-xl px-3 text-left text-sm transition-colors"
          >
            <Search className="size-[18px]" />
            {t("library.search.open")}
          </button>
        </div>
      ) : null}

      {sdk && !sdk.ready ? (
        <MissingTools onSetup={() => openSetup({ for: "emulator" })} />
      ) : null}

      {queue.jobs.length > 0 ? (
        <Downloads jobs={queue.jobs} sdkPath={sdkPath} />
      ) : null}

      {sdkPath ? (
        <>
          {catalogue.state === "loading" ? (
            <Group>
              <Row
                label={t("library.home.reading")}
                description={t("library.home.readingNote")}
              />
            </Group>
          ) : null}

          {catalogue.state === "error" ? (
            <Group title={t("library.home.problem")}>
              <Row
                label={t("library.home.unreadable")}
                description={catalogue.error}
              />
              <div className="group-row px-4 py-3">
                <Pill size="sm" onClick={() => void reloadImages()}>
                  <Restart className="size-4" />
                  {t("library.home.retry")}
                </Pill>
              </div>
            </Group>
          ) : null}

          {ready ? (
            <>
              <Notices
                unreachable={catalogue.unreachable}
                warning={catalogue.warning}
                error={catalogue.error}
              />

              <SectionHead title={t("library.home.installed")} />
              {installed.length === 0 ? (
                <Group>
                  <Row
                    label={t("library.home.emptyTitle")}
                    description={t("library.home.emptyBody")}
                  />
                </Group>
              ) : (
                installed.map((group) => (
                  <InstalledGroup
                    key={group.key}
                    group={group}
                    jobs={queue.byPackage}
                    onOpen={(image) =>
                      push(LIBRARY.image, { package: image.package })
                    }
                  />
                ))
              )}

              <SectionHead title={t("library.home.get")} />
              {stable.length > 0 ? (
                <Group
                  title={t("library.home.versions")}
                  footer={
                    hostAbi
                      ? t("library.home.versionsNote", { abi: hostAbi })
                      : undefined
                  }
                >
                  {shownStable.map((group) => (
                    <VersionRow
                      key={group.key}
                      group={group}
                      hostAbi={hostAbi}
                      jobs={queue.byPackage}
                      onOpen={() => push(LIBRARY.version, { key: group.key })}
                    />
                  ))}
                  {stable.length > RECENT ? (
                    <button
                      type="button"
                      data-pressable
                      aria-expanded={older}
                      onClick={() => setOlder((value) => !value)}
                      className="group-row text-ink flex min-h-12 w-full items-center justify-center px-4 text-sm"
                    >
                      {older
                        ? t("library.home.fewer")
                        : t("library.home.older", {
                            count: stable.length - RECENT,
                          })}
                    </button>
                  ) : null}
                </Group>
              ) : (
                <Group>
                  <Row label={t("library.home.emptyCatalogue")} />
                </Group>
              )}

              <Group footer={t("library.local.note")}>
                <LocalImageRow sdkPath={sdkPath} />
              </Group>

              {previews.length > 0 ? (
                <Group
                  title={t("library.home.previews")}
                  footer={t("library.home.previewsNote")}
                >
                  {previews.map((group) => (
                    <VersionRow
                      key={group.key}
                      group={group}
                      hostAbi={hostAbi}
                      jobs={queue.byPackage}
                      onOpen={() => push(LIBRARY.version, { key: group.key })}
                    />
                  ))}
                </Group>
              ) : null}
            </>
          ) : null}

          <ToolsGroup sdkPath={sdkPath} />

          <Group title={t("library.home.sdk")}>
            <Row
              label={t("library.licences.title")}
              description={
                ledger.state === "ready" &&
                ledger.licences.some((row) => !row.accepted)
                  ? t("library.licences.pendingNote")
                  : undefined
              }
              detail={
                ledger.state === "ready"
                  ? t("library.licences.count", {
                      accepted: ledger.licences.filter((row) => row.accepted)
                        .length,
                      total: ledger.licences.length,
                    })
                  : ledger.state === "error"
                    ? t("library.licences.unread")
                    : undefined
              }
              onPress={() => push(LIBRARY.licences)}
            />
            <Row
              label={t("library.home.location")}
              description={
                <span className="font-data break-all">{sdkPath}</span>
              }
            />
            <CacheRow sdkPath={sdkPath} />
          </Group>
        </>
      ) : null}
    </Screen>
  );
}

/* -------------------------------------------------------------------------
 * Pieces
 * ---------------------------------------------------------------------- */

/** Install a system image from a zip on this computer. */
function LocalImageRow({ sdkPath }: { sdkPath: string }) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const pick = async () => {
    setBusy(true);
    try {
      const pkg = await installLocalImage(sdkPath, t("library.local.dialog"));
      if (pkg) showSuccessToast(t("library.local.done"));
    } catch (err) {
      showErrorToast(t("library.local.failed"), String(err));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Row
      label={t("library.local.title")}
      description={busy ? t("library.local.busy") : t("library.local.body")}
      onPress={() => void pick()}
      disabled={busy}
    />
  );
}

/** What the download cache holds, and a way to empty it. */
function CacheRow({ sdkPath }: { sdkPath: string }) {
  const { t } = useTranslation();
  const read = useRead(downloadCache, sdkPath);
  const [busy, setBusy] = useState(false);
  const bytes = read.data ?? 0;
  const clear = async () => {
    setBusy(true);
    try {
      const freed = await clearDownloadCache();
      showSuccessToast(
        t("library.cache.cleared", { size: formatBytes(freed) }),
      );
    } catch (err) {
      showErrorToast(t("library.cache.failed"), String(err));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Row
      label={t("library.cache.title")}
      description={
        bytes > 0 ? t("library.cache.body") : t("library.cache.empty")
      }
      detail={read.data === null ? null : formatBytes(bytes)}
    >
      {bytes > 0 ? (
        <Pill
          size="sm"
          disabled={busy}
          aria-busy={busy}
          onClick={() => void clear()}
        >
          {t("library.cache.clear")}
        </Pill>
      ) : null}
    </Row>
  );
}

function SectionHead({ title }: { title: string }) {
  return (
    <h2 className="text-muted px-7 pb-2 text-xs font-medium tracking-[0.06em] uppercase">
      {title}
    </h2>
  );
}

function MissingTools({ onSetup }: { onSetup: () => void }) {
  const { t } = useTranslation();
  return (
    <div className="inset-group mx-4 mb-6 p-4">
      <p className="font-display text-ink text-base uppercase">
        {t("library.missing.title")}
      </p>
      <p className="text-muted mt-1 text-sm text-pretty">
        {t("library.missing.body")}
      </p>
      <Pill tone="solid" className="mt-3" onClick={onSetup}>
        {t("library.missing.action")}
      </Pill>
    </div>
  );
}

function Notices({
  unreachable,
  warning,
  error,
}: {
  unreachable: boolean;
  warning: string | null;
  error: string | null;
}) {
  const { t } = useTranslation();
  const lines = [
    unreachable ? t("library.home.offline") : null,
    warning ? t("library.home.partial", { warning }) : null,
    error ? t("library.home.rereadFailed", { error }) : null,
  ].filter((line): line is string => line !== null);
  if (lines.length === 0) return null;
  return (
    <Group>
      {lines.map((line) => (
        <Row key={line} label={line} />
      ))}
    </Group>
  );
}

function Downloads({
  jobs,
  sdkPath,
}: {
  jobs: InstallJob[];
  sdkPath: string | null;
}) {
  const { t } = useTranslation();
  const active = jobs.filter((job) => !job.terminal).length;
  const summary = queueSummary(jobs, t);
  return (
    <section aria-label={t("library.downloads.title")} className="px-4 pb-6">
      <div className="flex min-h-8 items-center justify-between gap-3 px-3 pb-2">
        <h3 className="text-muted text-xs font-medium tracking-[0.06em] uppercase">
          {t("library.downloads.title")}
        </h3>
        {active > 1 ? (
          <Pill
            size="sm"
            tone="ghost"
            className="-mr-2"
            onClick={() => void cancelAllDownloads()}
          >
            {t("library.downloads.cancelAll")}
          </Pill>
        ) : null}
      </div>
      <div className="inset-group">
        {jobs.map((job) => (
          <DownloadRow key={job.package} job={job} sdkPath={sdkPath} />
        ))}
      </div>
      {summary ? (
        <p className="font-data text-muted px-3 pt-2 text-xs">{summary}</p>
      ) : null}
    </section>
  );
}

function InstalledGroup({
  group,
  jobs,
  onOpen,
}: {
  group: VersionGroup;
  jobs: Record<string, InstallJob>;
  onOpen: (image: SystemImage) => void;
}) {
  const { t } = useTranslation();
  const images = group.images.filter((image) => image.installed);
  return (
    <Group
      title={
        <span className="flex items-baseline justify-between gap-3">
          <span>{versionName(group)}</span>
          <span className="font-data tracking-normal normal-case">
            {formatBytes(group.bytes)}
          </span>
        </span>
      }
    >
      {images.map((image) => {
        return (
          <Row
            key={image.package}
            icon={
              <PackageDrawing
                {...imageDrawing(image, jobs[image.package])}
                size={28}
              />
            }
            label={tagLabel(image.tag, t)}
            description={
              image.update_available
                ? t("library.image.updateShort", {
                    level: image.api_level,
                    abi: image.abi,
                  })
                : `API ${image.api_level} · ${image.abi}`
            }
            detail={
              image.size_bytes === null ? null : formatBytes(image.size_bytes)
            }
            onPress={() => onOpen(image)}
          />
        );
      })}
    </Group>
  );
}

function VersionRow({
  group,
  hostAbi,
  jobs,
  onOpen,
}: {
  group: VersionGroup;
  hostAbi: string | null;
  jobs: Record<string, InstallJob>;
  onOpen: () => void;
}) {
  const { t } = useTranslation();
  const pick = recommendedImage(group.images, hostAbi);
  const running = group.images.find(
    (image) => jobs[image.package] && !jobs[image.package].terminal,
  );
  const drawing: DrawingState = running
    ? imageDrawing(running, jobs[running.package])
    : group.installed > 0
      ? { phase: "seated", fraction: 1, still: true }
      : { phase: "blueprint", fraction: 0, still: true };
  const facts = [
    group.major === null
      ? t("library.home.codename")
      : t("library.home.api", { level: group.major }),
    group.installed > 0
      ? t("library.home.installedCount", { count: group.installed })
      : null,
    group.updates > 0
      ? t("library.home.updates", { count: group.updates })
      : null,
    running ? t("library.home.downloading") : null,
  ].filter(Boolean);

  return (
    <Row
      icon={<PackageDrawing {...drawing} size={28} />}
      label={versionName(group)}
      description={facts.join(" · ")}
      detail={
        pick && !pick.installed && pick.size_bytes !== null
          ? formatBytes(pick.size_bytes)
          : null
      }
      onPress={onOpen}
    />
  );
}
