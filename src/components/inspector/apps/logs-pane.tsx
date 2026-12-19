"use client";

/**
 * The log, on a screen of its own.
 *
 * Pushed from the Logcat section or from the palette. The header carries the
 * two verbs a reader reaches for while reading (follow or stop, and clear);
 * the toolbar says whose log this is and switches between the log, the
 * crashes recognised in it and a bug report. The log itself fills the screen
 * down to the tab bar, two lines per record, because a phone-width log cannot
 * carry five columns on one line.
 *
 * Follow-tail is the default and it releases the moment the user scrolls up —
 * a log that yanks itself back to the bottom while somebody is reading a stack
 * trace is worse than no follow at all. Scrolling back to the bottom re-arms
 * it, with no button to remember.
 */

import type { TFunction } from "i18next";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { Play, Stop, Trash } from "@/components/icons";
import { CrashList } from "@/components/inspector/apps/crashes";
import {
  chooseSavePath,
  fileSafe,
  fileStamp,
} from "@/components/inspector/apps/dialogs";
import { LogDetail } from "@/components/inspector/apps/log-detail";
import {
  crashRanges,
  LOG_ROW_FULL,
  LogView,
} from "@/components/inspector/apps/log-view";
import {
  LevelChoice,
  LogSearch,
  useFilterFields,
} from "@/components/inspector/apps/logcat-controls";
import { Announce, Verdict } from "@/components/inspector/apps/parts";
import { Actions, Meter, Segmented } from "@/components/inspector/kit";
import {
  Group,
  Pill,
  RoundButton,
  Row,
  Screen,
} from "@/components/phone/screen";
import { StatusDot } from "@/components/phone/status-dot";
import { useShell } from "@/components/shell/shell-context";
import { useDevice, useDevices } from "@/hooks/use-devices";
import {
  exportLogcatTo,
  isLive,
  refreshCrashes,
  useBugreport,
  useLogcat,
} from "@/hooks/use-logcat";
import { formatBytes, serialFor } from "@/lib/format";
import { cn } from "@/lib/utils";
import type {
  CrashReport,
  ExportOutcome,
  IceboxSupport,
  LogRecord,
} from "@/types/logs";

type View = "log" | "crashes" | "report";

export function LogsPane() {
  const { t } = useTranslation();
  const { selectedId, select } = useShell();
  const devices = useDevices();
  const selectedDevice = useDevice(selectedId);

  if (!selectedDevice) {
    return (
      <Screen
        title={t("inspectorApps.logcat.pane")}
        subtitle={t("inspectorApps.state.none")}
      >
        {devices.length === 0 ? (
          <p className="text-muted px-5 pb-6 text-sm text-pretty">
            {t("inspectorApps.logcat.noDevices")}
          </p>
        ) : (
          <Group title={t("inspectorApps.logcat.pickDevice")}>
            {devices.map((device) => (
              <Row
                key={device.id}
                icon={<StatusDot status={device.status} />}
                label={device.display_name}
                description={t(`common.status.${device.status}`)}
                detail={
                  device.status === "stopped" ? null : serialFor(device.port)
                }
                onPress={() => select(device.id)}
              />
            ))}
          </Group>
        )}
      </Screen>
    );
  }

  return <LogsSurface key={selectedDevice.id} deviceId={selectedDevice.id} />;
}

function LogsSurface({ deviceId }: { deviceId: string }) {
  const { t } = useTranslation();
  const device = useDevice(deviceId);
  const session = useLogcat(deviceId);
  const { fields, update } = useFilterFields(deviceId);
  const [view, setView] = useState<View>("log");
  const [follow, setFollow] = useState(true);
  const [wrap, setWrap] = useState(false);
  const [selected, setSelected] = useState<LogRecord | null>(null);
  const [jump, setJump] = useState<{ index: number } | null>(null);
  const [announcement, setAnnouncement] = useState<string | null>(null);
  const [snapshot, setSnapshot] = useState<IceboxSupport | null>(null);

  const box = useRef<HTMLDivElement | null>(null);
  const height = useMeasuredHeight(box, 360);
  const ranges = useMemo(() => crashRanges(session.crashes), [session.crashes]);
  const live = isLive(session.state);
  const name = device?.display_name ?? deviceId;

  useEffect(() => {
    if (session.state === "reconnecting") {
      setAnnouncement(t("inspectorApps.logcat.reconnecting"));
    }
  }, [session.state, t]);

  useEffect(() => {
    let alive = true;
    void refreshCrashes(deviceId).then((report: CrashReport | null) => {
      if (alive && report) setSnapshot(report.snapshot_on_crash);
    });
    return () => {
      alive = false;
    };
  }, [deviceId]);

  const onJump = useCallback(
    (seq: number) => {
      const index = session.records.findIndex((record) => record.seq >= seq);
      if (index < 0) return;
      setView("log");
      setFollow(false);
      setJump({ index });
    },
    [session.records],
  );

  const toggle = useCallback(async () => {
    if (live) {
      await session.stop();
      setAnnouncement(t("inspectorApps.announce.logStopped", { device: name }));
    } else {
      await session.start({ from_now: false });
      setAnnouncement(t("inspectorApps.announce.logStarted", { device: name }));
    }
  }, [live, session, t, name]);

  const filtered =
    fields.search.trim().length > 0 ||
    fields.tag.trim().length > 0 ||
    fields.pkg.trim().length > 0 ||
    fields.level !== "";

  return (
    <Screen
      title={t("inspectorApps.logcat.pane")}
      compact
      actions={
        <>
          <RoundButton
            label={
              live
                ? t("inspectorApps.logcat.stop")
                : t("inspectorApps.logcat.start")
            }
            onClick={() => void toggle()}
            disabled={
              session.state === "starting" ||
              session.state === "stopping" ||
              device?.status !== "running"
            }
            className="size-11"
          >
            {live ? <Stop className="size-5" /> : <Play className="size-5" />}
          </RoundButton>
          <RoundButton
            label={t("inspectorApps.logcat.clear")}
            onClick={session.clear}
            disabled={session.records.length === 0}
            className="size-11"
          >
            <Trash className="size-5" />
          </RoundButton>
        </>
      }
      toolbar={
        <div className="apps-screen flex flex-col gap-2">
          <p className="text-muted flex min-w-0 items-center gap-1.5 text-xs">
            {device ? <StatusDot status={device.status} size={10} /> : null}
            <span className="text-ink min-w-0 truncate" title={name}>
              {name}
            </span>
            {device ? (
              <>
                <span aria-hidden="true">·</span>
                <span className="font-data shrink-0">
                  {serialFor(device.port)}
                </span>
              </>
            ) : null}
            <span aria-hidden="true">·</span>
            <span className="shrink-0">
              {session.state === "reconnecting"
                ? t("inspectorApps.logcat.reconnectingShort")
                : live
                  ? t("inspectorApps.logcat.rate", { rate: session.rate })
                  : t("inspectorApps.logcat.summaryOff")}
            </span>
          </p>
          <Segmented<View>
            label={t("inspectorApps.logcat.views")}
            value={view}
            onChange={setView}
            options={[
              { value: "log", label: t("inspectorApps.logcat.tabLog") },
              {
                value: "crashes",
                label:
                  session.crashes.length > 0
                    ? `${t("inspectorApps.crashes.title")} ${session.crashes.length}`
                    : t("inspectorApps.crashes.title"),
              },
              { value: "report", label: t("inspectorApps.bugreport.short") },
            ]}
          />
        </div>
      }
    >
      <Announce message={announcement} />

      {/* ------------------------------------------------------------- log */}
      <div hidden={view !== "log"} className="apps-screen h-full">
        <div className="flex h-full flex-col gap-2 px-4 pt-1">
          <LogSearch
            value={fields.search}
            onChange={(next) => update({ search: next })}
            placeholder={t("inspectorApps.logcat.searchPlaceholder")}
          />
          <div className="flex gap-2">
            <LogSearch
              value={fields.pkg}
              onChange={(next) => update({ pkg: next })}
              placeholder={t("inspectorApps.logcat.packagePlaceholder")}
              className="font-data min-w-0 flex-[3] text-sm"
            />
            <LogSearch
              value={fields.tag}
              onChange={(next) => update({ tag: next })}
              placeholder={t("inspectorApps.logcat.tagPlaceholder")}
              className="font-data min-w-0 flex-[2] text-sm"
            />
          </div>
          <LevelChoice
            value={fields.level}
            onChange={(next) => update({ level: next }, true)}
            t={t}
          />

          {session.error ? (
            <p
              role="alert"
              className="text-sm font-medium text-pretty"
              style={{ color: "var(--error-ink)" }}
            >
              {session.error}
            </p>
          ) : null}

          <div ref={box} className="min-h-0 flex-1">
            {session.records.length > 0 ? (
              <LogView
                records={session.records}
                ranges={ranges}
                height={height}
                follow={follow}
                onFollowChange={setFollow}
                onPickTag={(tag) => update({ tag }, true)}
                scrollTo={jump}
                headDropped={session.viewDropped}
                wrap={wrap}
                selected={selected?.seq ?? null}
                onSelect={setSelected}
                t={t}
              />
            ) : (
              <EmptyLog
                live={live}
                filtered={filtered}
                canFollow={device?.status === "running"}
                onFollow={() => void toggle()}
                t={t}
              />
            )}
          </div>

          {selected ? (
            <LogDetail
              record={selected}
              onClose={() => setSelected(null)}
              t={t}
            />
          ) : null}

          <div className="flex min-h-11 flex-wrap items-center gap-x-3">
            <span className="text-muted min-w-0 flex-1 truncate text-xs">
              {follow
                ? t("inspectorApps.logcat.following")
                : t("inspectorApps.logcat.held")}
              {session.status && session.status.dropped > 0 ? (
                <span title={t("inspectorApps.logcat.droppedHint")}>
                  {" · "}
                  {t("inspectorApps.logcat.dropped", {
                    count: session.status.dropped,
                  })}
                </span>
              ) : null}
            </span>
            <Pill
              tone="ghost"
              size="sm"
              aria-pressed={wrap}
              className={cn(
                "-mr-1 h-11",
                wrap ? "text-ink" : "text-muted hover:text-ink",
              )}
              onClick={() => setWrap(!wrap)}
            >
              {t("inspectorApps.logcat.wrap")}
            </Pill>
            <ExportControl
              deviceId={deviceId}
              name={name}
              disabled={session.state === "idle"}
              t={t}
            />
          </div>
          {session.skipped > 0 ? (
            <div className="-mt-1 flex flex-wrap items-center gap-x-3">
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
          {session.closed ? (
            <p className="text-muted -mt-1 pb-1 text-xs text-pretty">
              {session.closed.stderr
                ? t("inspectorApps.logcat.closedWith", {
                    reason: session.closed.stderr,
                  })
                : t("inspectorApps.logcat.closed")}
            </p>
          ) : null}
        </div>
      </div>

      {/* --------------------------------------------------------- crashes */}
      <div hidden={view !== "crashes"} className="apps-screen px-5 pt-2 pb-6">
        <CrashList
          crashes={session.crashes}
          snapshot={snapshot}
          following={live}
          onJump={onJump}
          t={t}
        />
      </div>

      {/* ---------------------------------------------------------- report */}
      <div hidden={view !== "report"} className="apps-screen px-5 pt-2 pb-6">
        <BugreportControl deviceId={deviceId} t={t} />
      </div>
    </Screen>
  );
}

/* -------------------------------------------------------------------------
 * Empty
 * ---------------------------------------------------------------------- */

function EmptyLog({
  live,
  filtered,
  canFollow,
  onFollow,
  t,
}: {
  live: boolean;
  filtered: boolean;
  canFollow: boolean;
  onFollow: () => void;
  t: TFunction;
}) {
  return (
    <div className="apps-well flex h-full flex-col items-center justify-center gap-4 px-6 text-center">
      <p className="text-muted max-w-[28ch] text-sm text-pretty">
        {!live
          ? canFollow
            ? t("inspectorApps.logcat.notFollowing")
            : t("inspectorApps.state.needsRunning")
          : filtered
            ? t("inspectorApps.logcat.noMatch")
            : t("inspectorApps.logcat.followingNothing")}
      </p>
      {!live && canFollow ? (
        <Pill tone="solid" size="md" className="h-11" onClick={onFollow}>
          {t("inspectorApps.logcat.start")}
        </Pill>
      ) : null}
    </div>
  );
}

/* -------------------------------------------------------------------------
 * Export
 * ---------------------------------------------------------------------- */

function ExportControl({
  deviceId,
  name,
  disabled,
  t,
}: {
  deviceId: string;
  name: string;
  disabled: boolean;
  t: TFunction;
}) {
  const [busy, setBusy] = useState(false);
  const [outcome, setOutcome] = useState<ExportOutcome | null>(null);
  const [error, setError] = useState<string | null>(null);

  const run = useCallback(async () => {
    setError(null);
    setOutcome(null);
    try {
      // The save dialog asks the system's own "replace?" question.
      const path = await chooseSavePath(
        t("inspectorApps.logcat.exportPath"),
        `${fileSafe(name)}-logcat-${fileStamp()}.txt`,
        "txt",
      );
      if (!path) return;
      setBusy(true);
      setOutcome(await exportLogcatTo(deviceId, path));
    } catch (failure) {
      setError(String(failure));
    } finally {
      setBusy(false);
    }
  }, [deviceId, name, t]);

  return (
    <>
      <Pill
        tone="ghost"
        size="sm"
        className="text-muted hover:text-ink -mr-3 h-11"
        disabled={busy || disabled}
        onClick={() => void run()}
      >
        {t("inspectorApps.logcat.export")}
      </Pill>
      {outcome || error ? (
        <div className="w-full pb-2">
          {outcome ? (
            <Verdict
              ok
              title={t("inspectorApps.logcat.exported", {
                count: outcome.records,
                path: outcome.path,
              })}
              body={
                outcome.truncated
                  ? t("inspectorApps.logcat.exportTruncated", {
                      count: outcome.dropped,
                    })
                  : null
              }
              detailsLabel={t("inspectorApps.state.details")}
              hideLabel={t("inspectorApps.state.hideDetails")}
            />
          ) : null}
          {error ? (
            <Verdict
              ok={false}
              title={error}
              detailsLabel={t("inspectorApps.state.details")}
              hideLabel={t("inspectorApps.state.hideDetails")}
            />
          ) : null}
        </div>
      ) : null}
    </>
  );
}

/* -------------------------------------------------------------------------
 * Bug report
 * ---------------------------------------------------------------------- */

function BugreportControl({ deviceId, t }: { deviceId: string; t: TFunction }) {
  const report = useBugreport(deviceId);
  const [path, setPath] = useState("");
  const { suggestName } = report;

  const start = useCallback(async () => {
    const suggested = await suggestName();
    // The save dialog asks the system's own "replace?" question.
    const chosen = await chooseSavePath(
      t("inspectorApps.bugreport.path"),
      suggested || `bugreport-${fileStamp()}.zip`,
      "zip",
    );
    if (!chosen) return;
    setPath(chosen);
    await report.start(chosen);
  }, [suggestName, report, t]);

  const progress = report.progress;
  // The backend's 100% "pulling" event describes generation. Copying the
  // archive has no measured total of its own, so it is still indeterminate.
  const measured =
    progress?.phase === "generating" &&
    progress.total > 0 &&
    Number.isFinite(progress.percent);
  const fraction = measured ? progress.percent / 100 : null;
  const phaseLabel = t(`logs.bugreport.phase.${progress?.phase ?? "starting"}`);

  return (
    <div className="flex flex-col gap-4">
      <p className="text-muted text-sm text-pretty">
        {t("inspectorApps.bugreport.slow")}
      </p>
      {path ? (
        <p className="font-data text-muted text-xs break-all">{path}</p>
      ) : null}
      <Actions fill>
        {report.running ? (
          <Pill size="md" className="h-11" onClick={() => void report.cancel()}>
            {t("inspectorApps.bugreport.cancel")}
          </Pill>
        ) : (
          <Pill
            tone="solid"
            size="md"
            className="h-11"
            onClick={() => void start()}
          >
            {t("inspectorApps.bugreport.start")}
          </Pill>
        )}
      </Actions>

      {report.running ? (
        <div className="flex flex-col gap-2">
          <Meter value={fraction} label={t("inspectorApps.bugreport.title")} />
          <p className="font-data text-muted text-xs">
            {measured
              ? t("inspectorApps.bugreport.running", {
                  phase: phaseLabel,
                  percent: progress.percent,
                })
              : phaseLabel}
          </p>
        </div>
      ) : null}

      {report.outcome ? (
        <Verdict
          ok={report.outcome.status === "completed"}
          title={
            report.outcome.status === "completed"
              ? t("inspectorApps.bugreport.done", {
                  path: report.outcome.path ?? "",
                  size: formatBytes(report.outcome.bytes),
                })
              : report.outcome.message
          }
          body={
            report.outcome.device_still_working
              ? t("inspectorApps.bugreport.cancelledBusy")
              : null
          }
          detailsLabel={t("inspectorApps.state.details")}
          hideLabel={t("inspectorApps.state.hideDetails")}
        />
      ) : null}

      {report.error ? (
        <Verdict
          ok={false}
          title={report.error}
          detailsLabel={t("inspectorApps.state.details")}
          hideLabel={t("inspectorApps.state.hideDetails")}
        />
      ) : null}
    </div>
  );
}

/* -------------------------------------------------------------------------
 * Measuring
 * ---------------------------------------------------------------------- */

/**
 * The pixel height a windowed list may use.
 *
 * A virtual list needs a number, and a flex child cannot supply one, so the
 * box the list fills is measured.
 */
function useMeasuredHeight(
  ref: React.RefObject<HTMLDivElement | null>,
  fallback: number,
) {
  const [height, setHeight] = useState(fallback);

  useEffect(() => {
    const element = ref.current;
    if (!element || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      for (const entry of entries) {
        const next = Math.floor(entry.contentRect.height);
        if (next > 0) setHeight(Math.max(LOG_ROW_FULL * 3, next));
      }
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, [ref]);

  return height;
}
