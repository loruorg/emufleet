"use client";

/**
 * Logcat in the section card.
 *
 * Deliberately not the whole log surface: a card cannot carry a timestamp, a
 * pid, a tag and a message and still be readable. This is the live rate, the
 * controls and the newest lines — is it following, how fast, has anything
 * crashed — with the full log screen one press away.
 */

import type { TFunction } from "i18next";
import { useCallback, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import { CrashList } from "@/components/inspector/apps/crashes";
import { crashRanges, LogView } from "@/components/inspector/apps/log-view";
import {
  LevelChoice,
  LogSearch,
  RateTrace,
  useFilterFields,
} from "@/components/inspector/apps/logcat-controls";
import { Announce } from "@/components/inspector/apps/parts";
import { Actions, Body, Caption, Figure } from "@/components/inspector/kit";
import { Pill } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import { isLive, useLogcat } from "@/hooks/use-logcat";
import type { Device } from "@/types/device";

const VIEW_HEIGHT = 248;

export function LogcatSection({ device }: { device: Device }) {
  const { t } = useTranslation();
  const { setPane } = useShell();
  const session = useLogcat(device.id);
  const { fields, update } = useFilterFields(device.id);
  const [follow, setFollow] = useState(true);
  const [announcement, setAnnouncement] = useState<string | null>(null);

  const ranges = useMemo(() => crashRanges(session.crashes), [session.crashes]);
  const running = device.status === "running";
  const live = isLive(session.state);

  const toggle = useCallback(async () => {
    if (live) {
      await session.stop();
      setAnnouncement(
        t("inspectorApps.announce.logStopped", { device: device.display_name }),
      );
    } else {
      await session.start({ from_now: true });
      setAnnouncement(
        t("inspectorApps.announce.logStarted", { device: device.display_name }),
      );
    }
  }, [live, session, t, device.display_name]);

  if (!running) {
    return (
      <Body>
        <p className="text-muted text-sm text-pretty">
          {t("inspectorApps.state.needsRunning")}
        </p>
      </Body>
    );
  }

  return (
    <Body>
      <Announce message={announcement} />

      <Figure>
        <RateTrace
          rate={session.rate}
          arrival={session.arrival}
          status={session.status}
          viewLines={session.records.length}
          live={live}
          t={t}
        />
      </Figure>

      <Actions fill>
        <Pill
          tone={live ? "soft" : "solid"}
          size="md"
          className="h-11"
          onClick={() => void toggle()}
          disabled={
            session.state === "starting" || session.state === "stopping"
          }
        >
          {session.state === "starting"
            ? t("inspectorApps.logcat.starting")
            : live
              ? t("inspectorApps.logcat.stop")
              : t("inspectorApps.logcat.start")}
        </Pill>
        <Pill size="md" className="h-11" onClick={() => setPane("logs")}>
          {t("inspectorApps.logcat.openPane")}
        </Pill>
      </Actions>

      {session.state === "reconnecting" ? (
        <p className="text-muted text-sm text-pretty" role="status">
          {t("inspectorApps.logcat.reconnecting")}
        </p>
      ) : null}

      <div className="flex flex-col gap-2">
        <LevelChoice
          value={fields.level}
          onChange={(next) => update({ level: next }, true)}
          t={t}
        />
        <LogSearch
          value={fields.search}
          onChange={(next) => update({ search: next })}
          placeholder={t("inspectorApps.logcat.searchPlaceholder")}
        />
        <LogSearch
          value={fields.tag}
          onChange={(next) => update({ tag: next })}
          placeholder={t("inspectorApps.logcat.tagPlaceholder")}
          className="font-data text-sm"
        />
      </div>

      {session.error ? (
        <p
          role="alert"
          className="text-sm font-medium text-pretty"
          style={{ color: "var(--error-ink)" }}
        >
          {session.error}
        </p>
      ) : null}

      {session.records.length > 0 ? (
        <div className="flex flex-col gap-2">
          <LogView
            records={session.records}
            ranges={ranges}
            height={VIEW_HEIGHT}
            follow={follow}
            onFollowChange={setFollow}
            dense
            onPickTag={(tag) => update({ tag }, true)}
            headDropped={session.viewDropped}
            t={t}
          />
          <div className="flex min-h-11 flex-wrap items-center gap-x-2">
            <span className="text-muted min-w-0 flex-1 text-xs">
              {follow
                ? t("inspectorApps.logcat.following")
                : t("inspectorApps.logcat.held")}
            </span>
            <Pill
              tone="ghost"
              size="sm"
              className="text-muted hover:text-ink -mr-3 h-11"
              onClick={session.clear}
            >
              {t("inspectorApps.logcat.clear")}
            </Pill>
          </div>
        </div>
      ) : (
        <p className="text-muted text-sm text-pretty">
          {live
            ? t("inspectorApps.logcat.followingNothing")
            : t("inspectorApps.logcat.notFollowing")}
        </p>
      )}

      {session.status && session.status.dropped > 0 ? (
        <p className="text-muted text-xs text-pretty">
          {t("inspectorApps.logcat.dropped", { count: session.status.dropped })}
          {" · "}
          {t("inspectorApps.logcat.droppedHint")}
        </p>
      ) : null}

      {session.skipped > 0 ? (
        <div className="flex flex-wrap items-center gap-x-3">
          <p className="text-muted min-w-0 flex-1 text-xs text-pretty">
            {t("inspectorApps.logcat.skipped", { count: session.skipped })}
          </p>
          <Pill
            tone="ghost"
            size="sm"
            className="text-muted hover:text-ink -mr-3 h-11"
            onClick={() => void session.reload()}
          >
            {t("inspectorApps.logcat.reload")}
          </Pill>
        </div>
      ) : null}

      <Caption
        aside={session.crashes.length > 0 ? session.crashes.length : undefined}
      >
        {t("inspectorApps.crashes.title")}
      </Caption>
      <CrashList
        crashes={session.crashes.slice(0, 3)}
        snapshot={null}
        following={live}
        t={t}
      />
    </Body>
  );
}

/**
 * What the device screen's row shows.
 *
 * A crash count that only exists inside a section is a crash nobody sees, so
 * it outranks the rate here.
 */
export function LogcatSummary({ device, t }: { device: Device; t: TFunction }) {
  const session = useLogcat(device.id);
  const live = isLive(session.state);

  if (session.crashes.length > 0) {
    return (
      <span className="text-ink font-medium">
        {t("inspectorApps.crashes.count", { count: session.crashes.length })}
      </span>
    );
  }
  if (!live) return <span>{t("inspectorApps.logcat.summaryOff")}</span>;
  return (
    <span className="text-ink">
      {t("inspectorApps.logcat.rate", { rate: session.rate })}
    </span>
  );
}
