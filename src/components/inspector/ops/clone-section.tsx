"use client";

import type { TFunction } from "i18next";
import { useEffect, useId, useState } from "react";

import {
  Actions,
  Body,
  Field,
  Meter,
  TextInput,
} from "@/components/inspector/kit";
import { Pill } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import { Failure, Note, Waiting } from "@/components/ui/states";
import {
  announce,
  cancelClone,
  dismissClone,
  loadClonePreflight,
  startClone,
  useOps,
} from "@/hooks/use-ops";
import {
  ellipsizeMiddle,
  formatBytes,
  formatCount,
  formatPercent,
  NO_VALUE,
} from "@/lib/format";
import { useAnimatedNumber, useChangeFlash } from "@/lib/motion";
import { cn } from "@/lib/utils";
import type { Device } from "@/types/device";

/**
 * A full copy of the AVD, with its own userdata.
 *
 * It moves gigabytes, so it reports gigabytes: a real percentage, the bytes
 * and files copied, the file being written now, and a cancel that works.
 */

export function CloneSummary({ device }: { device: Device }) {
  const progress = useOps((ops) => ops.clones[device.id]);
  const preflight = useOps((ops) => ops.clonePreflight[device.id]);

  if (progress && progress.phase !== "done" && progress.phase !== "failed") {
    return <span>{formatPercent(progress.percent / 100)}</span>;
  }
  if (!preflight) return <span>{NO_VALUE}</span>;
  return <span>{formatBytes(preflight.totals.bytes)}</span>;
}

export function CloneBody({ device, t }: { device: Device; t: TFunction }) {
  const { refresh, openDevice } = useShell();
  const preflight = useOps((ops) => ops.clonePreflight[device.id] ?? null);
  const progress = useOps((ops) => ops.clones[device.id] ?? null);
  const busy = useOps((ops) => ops.busy);
  const [name, setName] = useState("");
  const [touched, setTouched] = useState(false);
  const fieldId = useId();

  const working = busy[`clone:${device.id}`] === true;
  const cancelling = busy[`clone.cancel:${device.id}`] === true;

  // The measurement walks the AVD rather than guessing. It is asked for again
  // when the device's status changes, so a reason such as "running" never
  // outlives the state it names.
  const status = device.status;
  useEffect(() => {
    if (status === "booting" || status === "stopping") return;
    void loadClonePreflight(device.id);
  }, [device.id, status]);

  const suggested = preflight?.suggestedName ?? "";
  const value = touched ? name : suggested;

  const active =
    progress !== null &&
    (progress.phase === "measuring" ||
      progress.phase === "copying" ||
      progress.phase === "finishing");
  const finished = progress?.phase === "done";
  const failed = progress?.phase === "failed";
  const cancelled = progress?.phase === "cancelled";

  if (!preflight && !progress) {
    return (
      <Body>
        <Waiting>{t("ops.clone.loading")}</Waiting>
      </Body>
    );
  }

  return (
    <Body>
      {preflight && !progress ? (
        <p className="font-data text-muted px-1 text-xs">
          {formatBytes(preflight.totals.bytes)} ·{" "}
          {t("ops.clone.totals", {
            files: formatCount(preflight.totals.files),
          })}
        </p>
      ) : null}

      {progress ? (
        <CloneProgressView
          t={t}
          phase={progress.phase}
          percent={progress.percent}
          copiedBytes={progress.copiedBytes}
          totalBytes={progress.totalBytes}
          copiedFiles={progress.copiedFiles}
          totalFiles={progress.totalFiles}
          currentFile={progress.currentFile}
        />
      ) : (
        <p className="text-muted px-1 text-sm text-pretty">
          {t("ops.clone.lead")}
        </p>
      )}

      {active ? (
        <Actions fill>
          <Pill
            tone="ghost"
            size="md"
            data-destructive=""
            className="h-11"
            disabled={cancelling}
            onClick={() => void cancelClone(device.id)}
          >
            {cancelling ? t("ops.clone.cancelling") : t("ops.clone.cancel")}
          </Pill>
        </Actions>
      ) : null}

      {finished && progress ? (
        <div className="flex flex-col gap-3">
          <Note tone="ink" className="px-1">
            {t("ops.clone.done", {
              name: ellipsizeMiddle(progress.newDeviceId, 22),
            })}
          </Note>
          <Actions fill>
            <Pill
              tone="soft"
              size="md"
              className="h-11"
              onClick={() => {
                dismissClone(device.id);
                openDevice(progress.newDeviceId);
              }}
            >
              {t("ops.clone.openClone")}
            </Pill>
          </Actions>
        </div>
      ) : null}

      {(failed || cancelled) && progress ? (
        <Failure
          title={
            cancelled ? t("ops.clone.phase.cancelled") : t("ops.clone.failed")
          }
          detail={progress.message ?? t("ops.clone.failed")}
          action={t("ops.common.retry")}
          onAction={() => {
            dismissClone(device.id);
            void loadClonePreflight(device.id);
          }}
        />
      ) : null}

      {active ? null : (
        <div className="flex flex-col gap-3">
          <Field label={t("ops.clone.nameLabel")} htmlFor={fieldId}>
            <TextInput
              id={fieldId}
              value={value}
              onChange={(event) => {
                setTouched(true);
                setName(event.target.value);
              }}
              disabled={working}
              maxLength={80}
              autoComplete="off"
              spellCheck={false}
            />
          </Field>
          <Actions fill>
            <Pill
              tone="solid"
              size="lg"
              disabled={
                working ||
                (preflight
                  ? !preflight.canClone || preflight.alreadyCloning
                  : true)
              }
              onClick={async () => {
                announce(
                  t("ops.live.cloneStarted", { name: device.display_name }),
                );
                const created = await startClone(
                  device.id,
                  value.trim() || null,
                );
                if (created) {
                  await refresh();
                  announce(
                    t("ops.live.cloneDone", { name: created.display_name }),
                  );
                }
              }}
            >
              {t("ops.clone.start")}
            </Pill>
          </Actions>
        </div>
      )}

      {preflight && !preflight.canClone && preflight.blockedReason ? (
        <Note tone="ink" className="px-1">
          {preflight.blockedReason}
        </Note>
      ) : null}

      {preflight?.alreadyCloning && !active ? (
        <Note tone="ink" className="px-1">
          {t("ops.clone.alreadyCloning")}
        </Note>
      ) : null}
    </Body>
  );
}

function CloneProgressView({
  t,
  phase,
  percent,
  copiedBytes,
  totalBytes,
  copiedFiles,
  totalFiles,
  currentFile,
}: {
  t: TFunction;
  phase: string;
  percent: number;
  copiedBytes: number;
  totalBytes: number;
  copiedFiles: number;
  totalFiles: number;
  currentFile: string | null;
}) {
  const shown = useAnimatedNumber(percent);
  const fresh = useChangeFlash(copiedBytes);
  const measuring = phase === "measuring";

  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-baseline justify-between gap-3 px-1">
        <span className="text-ink text-base font-medium">
          {t(`ops.clone.phase.${phase}`)}
        </span>
        <span className="font-data text-ink text-xl" data-numeric>
          {Math.round(Number(shown))}%
        </span>
      </div>

      <Meter
        value={measuring ? null : percent / 100}
        label={t(`ops.clone.phase.${phase}`)}
      />

      <div className="flex items-baseline justify-between gap-3 px-1">
        <span
          className={cn(
            "font-data text-xs transition-colors duration-200",
            fresh ? "text-ink" : "text-muted",
          )}
        >
          {formatBytes(copiedBytes)} / {formatBytes(totalBytes)}
        </span>
        <span className="font-data text-muted text-xs">
          {formatCount(copiedFiles)} / {formatCount(totalFiles)}
        </span>
      </div>

      {currentFile ? (
        <p
          title={currentFile}
          className="text-faint font-data truncate px-1 text-xs"
        >
          {currentFile}
        </p>
      ) : null}
    </div>
  );
}
