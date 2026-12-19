"use client";

/**
 * A quiet notice above the tab bar when a new version exists: the version,
 * then the download with its progress, then "Restart to update". A copy that
 * cannot replace itself says why and offers the release page. The launch
 * check starts here, once, when the setting allows it.
 */

import { useEffect } from "react";
import { useTranslation } from "react-i18next";

import { Button } from "@/components/ui/button";
import {
  fraction,
  installsInPlace,
  noticeVisible,
  type UpdaterPhase,
  updateOf,
} from "@/components/updater/model";
import {
  checkAtLaunch,
  dismissUpdate,
  downloadUpdate,
  openReleasePage,
  restartToUpdate,
  retryUpdate,
  useUpdater,
} from "@/components/updater/store";
import { useAppSettings } from "@/hooks/use-settings";

export function UpdateNotice() {
  const { checkForUpdates } = useAppSettings();
  const { state, dismissedVersion } = useUpdater();

  useEffect(() => {
    checkAtLaunch(checkForUpdates);
  }, [checkForUpdates]);

  const update = updateOf(state);
  if (!update || !noticeVisible(state, dismissedVersion)) return null;

  return (
    <div
      role="status"
      aria-live="polite"
      className="bg-float text-ink lip cast fixed inset-x-3 z-30 mx-auto flex max-w-[32.5rem] flex-col gap-3 rounded-[22px] px-4 py-3.5"
      style={{ bottom: "calc(var(--bar-bottom) + 0.75rem)" }}
    >
      <NoticeBody state={state} />
    </div>
  );
}

function NoticeBody({ state }: { state: UpdaterPhase }) {
  const { t } = useTranslation();
  const update = updateOf(state);
  if (!update) return null;
  const version = update.version;

  if (update.install.kind === "manual") {
    return (
      <>
        <Text
          title={t("updater.available", { version })}
          detail={t(`updater.manual.${update.install.reason}`)}
        />
        <Actions>
          <Button variant="quiet" size="sm" onClick={dismissUpdate}>
            {t("updater.later")}
          </Button>
          <Button
            variant="solid"
            size="sm"
            onClick={() => openReleasePage(version)}
          >
            {t("updater.releasePage")}
          </Button>
        </Actions>
      </>
    );
  }

  switch (state.phase) {
    case "available":
      return (
        <>
          <Text title={t("updater.available", { version })} />
          <Actions>
            <Button variant="quiet" size="sm" onClick={dismissUpdate}>
              {t("updater.later")}
            </Button>
            <Button variant="solid" size="sm" onClick={downloadUpdate}>
              {t("updater.download")}
            </Button>
          </Actions>
        </>
      );
    case "downloading": {
      const share = fraction(state.progress);
      return (
        <>
          <Text
            title={t("updater.downloading", { version })}
            detail={
              share === null
                ? undefined
                : t("updater.progress", { percent: Math.round(share * 100) })
            }
          />
          <Meter share={share} />
        </>
      );
    }
    case "ready":
    case "restarting":
      return (
        <>
          <Text
            title={t(
              state.phase === "ready" ? "updater.ready" : "updater.restarting",
              { version },
            )}
          />
          <Actions>
            <Button
              variant="solid"
              size="sm"
              disabled={state.phase === "restarting"}
              aria-busy={state.phase === "restarting"}
              onClick={restartToUpdate}
            >
              {t("updater.restart")}
            </Button>
          </Actions>
        </>
      );
    case "failed":
      return (
        <>
          <Text
            title={t(`updater.failed.${state.step}`)}
            detail={state.error}
          />
          <Actions>
            <Button variant="quiet" size="sm" onClick={dismissUpdate}>
              {t("updater.later")}
            </Button>
            {installsInPlace(update) ? (
              <Button variant="solid" size="sm" onClick={retryUpdate}>
                {t("updater.retry")}
              </Button>
            ) : null}
          </Actions>
        </>
      );
    default:
      return null;
  }
}

function Text({ title, detail }: { title: string; detail?: string }) {
  return (
    <div className="min-w-0">
      <p className="text-sm leading-5">{title}</p>
      {detail ? (
        <p className="text-muted mt-0.5 text-xs leading-4 text-pretty break-words">
          {detail}
        </p>
      ) : null}
    </div>
  );
}

function Actions({ children }: { children: React.ReactNode }) {
  return <div className="flex justify-end gap-2">{children}</div>;
}

/** A full-round meter. An unknown size shows an empty track. */
function Meter({ share }: { share: number | null }) {
  return (
    <div
      role="progressbar"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={share === null ? undefined : Math.round(share * 100)}
      className="bg-track h-1 overflow-hidden rounded-full"
    >
      <div
        className="bg-ink h-full rounded-full transition-[width] duration-200"
        style={{ width: `${Math.round((share ?? 0) * 100)}%` }}
      />
    </div>
  );
}
