"use client";

import type { TFunction } from "i18next";
import { useId, useState } from "react";

import {
  ErrorNote,
  Loading,
  Note,
  Notice,
  NumberInput,
} from "@/components/inspector/device/controls";
import {
  PartitionFigure,
  Sequence,
  type SequenceStep,
} from "@/components/inspector/device/instruments";
import {
  Actions,
  Body,
  Fact,
  Field,
  Figure,
  Range,
  Rows,
} from "@/components/inspector/kit";
import { Pill } from "@/components/phone/screen";
import {
  diskResource,
  GIB,
  gibCeil,
  growthCeiling,
  useDisk,
  usePending,
} from "@/hooks/use-disk";
import { isActiveStatus } from "@/lib/device-status";
import { formatBytes, NO_VALUE } from "@/lib/format";
import { showSuccessToast } from "@/lib/toast-utils";
import type { Device } from "@/types/device";

/**
 * The data-partition resize.
 *
 * Growing keeping data is two operations with a reboot between them, so this
 * shows the position in that sequence rather than a spinner, and the capacity
 * figure is drawn at one fixed bytes-per-pixel so the partition that already
 * exists keeps exactly the same width while the new space extends past it.
 * Shrinking is never offered; the emulator cannot do it.
 */

/** `6442450944` → `6 GB`. Whole numbers where they are whole, for a summary. */
function bytesShort(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < GIB) return formatBytes(bytes);
  const gb = bytes / GIB;
  return `${Number.isInteger(gb) ? gb : gb.toFixed(1)} GB`;
}

export function DiskSummary({ device, t }: { device: Device; t: TFunction }) {
  const entry = diskResource.useEntry(device.id, undefined, device.status);
  const pending = usePending(device.id, device.status);
  const info = entry.data;

  if (pending) {
    return (
      <span>
        {t("deviceInspector.disk.pendingSummary", {
          from: bytesShort(pending.previousBytes),
          to: bytesShort(pending.targetBytes),
        })}
      </span>
    );
  }
  if (!info) return <span className="text-muted">{NO_VALUE}</span>;
  return <span>{bytesShort(info.current_bytes)}</span>;
}

export function DiskBody({ device, t }: { device: Device; t: TFunction }) {
  const ids = useId();
  const disk = useDisk(device.id, true, device.status);
  const [targetGib, setTargetGib] = useState<number | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [detailOpen, setDetailOpen] = useState(false);

  if (disk.loading) {
    return (
      <Body>
        <Loading label={t("deviceInspector.disk.reading")} />
      </Body>
    );
  }

  const info = disk.info;
  if (disk.error || !info) {
    return (
      <Body>
        <ErrorNote
          title={t("deviceInspector.disk.readFailed")}
          detail={disk.error ?? t("deviceInspector.disk.readFailed")}
          actionLabel={t("deviceInspector.disk.retry")}
          onAction={() => void disk.reload()}
        />
      </Body>
    );
  }

  const active = isActiveStatus(device.status);
  const scaleBytes = growthCeiling(info.current_bytes);
  const minGib = gibCeil(info.min_growth_bytes);
  const maxGib = Math.floor(scaleBytes / GIB);
  const chosenGib = Math.min(
    Math.max(
      targetGib ?? Math.max(minGib, gibCeil(info.current_bytes) * 2),
      minGib,
    ),
    maxGib,
  );
  const targetBytes = chosenGib * GIB;
  const pending = disk.pending;

  const figureNow = pending ? pending.previousBytes : info.current_bytes;
  const figureAfter = pending ? pending.targetBytes : targetBytes;
  const steps = [...(disk.outcome?.steps ?? []), ...(disk.guest?.steps ?? [])];

  return (
    <Body>
      <Figure>
        <PartitionFigure
          currentBytes={figureNow}
          targetBytes={figureAfter}
          scaleBytes={scaleBytes}
          nowLabel={t("deviceInspector.disk.current")}
          afterLabel={t("deviceInspector.disk.target")}
          nowValue={formatBytes(figureNow)}
          afterValue={formatBytes(figureAfter)}
          growthValue={formatBytes(Math.max(0, figureAfter - figureNow))}
        />
      </Figure>

      {pending ? (
        <PendingSequence device={device} disk={disk} t={t} />
      ) : (
        <GrowControls
          device={device}
          disk={disk}
          t={t}
          ids={ids}
          minGib={minGib}
          maxGib={maxGib}
          chosenGib={chosenGib}
          targetBytes={targetBytes}
          onTarget={setTargetGib}
          active={active}
          confirming={confirming}
          setConfirming={setConfirming}
        />
      )}

      {disk.actionError ? (
        <ErrorNote
          title={t(
            disk.actionError.action === "finish"
              ? "deviceInspector.disk.finishFailed"
              : disk.actionError.action === "rollback"
                ? "deviceInspector.disk.rollbackFailed"
                : "deviceInspector.disk.growFailed",
          )}
          detail={disk.actionError.message}
        />
      ) : null}

      {disk.guest?.needs_wipe ? (
        <Note tone="error">{t("deviceInspector.disk.needsWipe")}</Note>
      ) : null}
      {disk.outcome?.wiped ? (
        <Note tone="ink">{t("deviceInspector.disk.wiped")}</Note>
      ) : null}

      {steps.length > 0 ? (
        <div className="flex flex-col items-start gap-2">
          <Pill
            tone="ghost"
            size="md"
            className="-ml-3 h-11"
            aria-expanded={detailOpen}
            onClick={() => setDetailOpen(!detailOpen)}
          >
            {detailOpen
              ? t("deviceInspector.disk.hideDetail")
              : t("deviceInspector.disk.showDetail")}
          </Pill>
          {detailOpen ? (
            <ol
              aria-label={t("deviceInspector.disk.detail")}
              className="flex w-full flex-col gap-1.5 rounded-xl px-3.5 py-3"
              style={{ background: "var(--sec-well)" }}
            >
              {steps.map((step, index) => (
                <li
                  // Steps are a command log: the same command can repeat, so
                  // position is the only stable identity.
                  key={`${index}-${step}`}
                  className="sec-arrive font-data text-muted text-xs break-all"
                  style={{ "--i": Math.min(index, 8) } as React.CSSProperties}
                >
                  {step}
                </li>
              ))}
            </ol>
          ) : null}
        </div>
      ) : null}

      <Rows>
        <Fact
          label={t("deviceInspector.disk.capacity")}
          value={formatBytes(info.current_bytes)}
        />
        <Fact
          label={t("deviceInspector.disk.configured")}
          value={
            info.configured_bytes === null
              ? NO_VALUE
              : formatBytes(info.configured_bytes)
          }
          muted
        />
        <Fact
          label={t("deviceInspector.disk.floor")}
          value={formatBytes(info.min_bytes)}
          muted
        />
        <Fact
          label={t("deviceInspector.disk.alignment")}
          value={`${info.alignment_bytes} B`}
          muted
        />
        <Fact
          label={t("deviceInspector.disk.images")}
          value={
            [
              info.base_present ? t("deviceInspector.disk.base") : null,
              info.overlay_present ? t("deviceInspector.disk.overlay") : null,
            ]
              .filter(Boolean)
              .join(" · ") || t("deviceInspector.disk.none")
          }
          muted
        />
      </Rows>
    </Body>
  );
}

/* -------------------------------------------------------------------------
 * Growing
 * ---------------------------------------------------------------------- */

function GrowControls({
  device,
  disk,
  t,
  ids,
  minGib,
  maxGib,
  chosenGib,
  targetBytes,
  onTarget,
  active,
  confirming,
  setConfirming,
}: {
  device: Device;
  disk: ReturnType<typeof useDisk>;
  t: TFunction;
  ids: string;
  minGib: number;
  maxGib: number;
  chosenGib: number;
  targetBytes: number;
  onTarget: (gib: number) => void;
  active: boolean;
  confirming: boolean;
  setConfirming: (value: boolean) => void;
}) {
  const info = disk.info;
  if (!info) return null;
  const busy = disk.busy === "resize";
  const wipe = info.wipe_required;
  const locked = active || busy;

  const grow = () => {
    setConfirming(false);
    void disk
      .resize(targetBytes, wipe)
      .then((outcome) => {
        showSuccessToast(
          t("deviceInspector.disk.grown", {
            value: formatBytes(outcome.target_bytes),
          }),
        );
      })
      .catch(() => {
        // Rendered by the ErrorNote on this surface.
      });
  };

  return (
    <>
      {active ? (
        <Notice
          title={t("deviceInspector.disk.blockedRunning", {
            name: device.display_name,
          })}
        />
      ) : null}

      <Field
        label={t("deviceInspector.disk.targetLabel")}
        htmlFor={`${ids}-target`}
        aside={`${minGib}–${maxGib} ${t("deviceInspector.disk.targetUnit")}`}
        hint={t("deviceInspector.disk.atLeast", {
          value: formatBytes(info.min_growth_bytes),
        })}
      >
        <NumberInput
          id={`${ids}-target`}
          label={t("deviceInspector.disk.targetLabel")}
          value={chosenGib}
          onChange={onTarget}
          min={minGib}
          max={maxGib}
          suffix={t("deviceInspector.disk.targetUnit")}
          disabled={locked}
        />
        {maxGib > minGib ? (
          <Range
            label={t("deviceInspector.disk.targetLabel")}
            valueText={formatBytes(targetBytes)}
            value={chosenGib}
            min={minGib}
            max={maxGib}
            onChange={onTarget}
            disabled={locked}
          />
        ) : null}
      </Field>

      <Note className="px-1">
        {t(`deviceInspector.disk.tier.${info.tier}`)}
      </Note>

      {active ? null : confirming ? (
        <div className="flex flex-col gap-3">
          <div className="flex flex-col gap-1 px-1">
            <p className="text-ink text-sm font-medium text-pretty">
              {t("deviceInspector.disk.wipeConfirmTitle", {
                value: formatBytes(targetBytes),
              })}
            </p>
            <p className="text-muted text-xs text-pretty">
              {t("deviceInspector.disk.wipeConfirmBody", {
                name: device.display_name,
              })}
            </p>
          </div>
          <Actions fill>
            <Pill
              tone="solid"
              size="lg"
              data-destructive=""
              onClick={grow}
              disabled={busy}
            >
              {t("deviceInspector.disk.wipeConfirm")}
            </Pill>
            <Pill tone="soft" size="lg" onClick={() => setConfirming(false)}>
              {t("deviceInspector.disk.cancel")}
            </Pill>
          </Actions>
        </div>
      ) : (
        <Actions fill>
          {wipe ? (
            <Pill
              tone="soft"
              size="lg"
              data-destructive=""
              disabled={busy}
              onClick={() => setConfirming(true)}
            >
              {busy
                ? t("deviceInspector.disk.growing")
                : t("deviceInspector.disk.wipeAsk")}
            </Pill>
          ) : (
            <Pill tone="solid" size="lg" disabled={busy} onClick={grow}>
              {busy
                ? t("deviceInspector.disk.growing")
                : t("deviceInspector.disk.grow", {
                    value: formatBytes(targetBytes),
                  })}
            </Pill>
          )}
        </Actions>
      )}
    </>
  );
}

/* -------------------------------------------------------------------------
 * Finishing
 * ---------------------------------------------------------------------- */

function PendingSequence({
  device,
  disk,
  t,
}: {
  device: Device;
  disk: ReturnType<typeof useDisk>;
  t: TFunction;
}) {
  const pending = disk.pending;
  if (!pending) return null;

  const running = device.status === "running";
  const booting = device.status === "booting";
  const finished = disk.guest?.resized === true;
  const finishing = disk.busy === "finish";

  const steps: SequenceStep[] = [
    {
      id: "resize",
      label: t("deviceInspector.disk.steps.resize"),
      done: true,
      running: false,
    },
    {
      id: "restart",
      label: t("deviceInspector.disk.steps.restart"),
      done: running || finished,
      running: booting,
    },
    {
      id: "finish",
      label: t("deviceInspector.disk.steps.finish"),
      done: finished,
      running: finishing,
    },
  ];

  const state = finished
    ? t("deviceInspector.disk.stepState.done", {
        value: formatBytes(disk.guest?.data_bytes ?? pending.targetBytes),
      })
    : finishing
      ? t("deviceInspector.disk.stepState.finishRunning")
      : booting
        ? t("deviceInspector.disk.stepState.restartRunning")
        : running
          ? t("deviceInspector.disk.stepState.finishIdle")
          : t("deviceInspector.disk.stepState.restartIdle", {
              name: device.display_name,
            });

  return (
    <>
      <div className="flex flex-col gap-2.5">
        <Sequence steps={steps} label={t("deviceInspector.disk.sequence")} />
        <p
          key={state}
          role="status"
          className="tick-in text-ink px-1 text-sm text-pretty"
        >
          {state}
        </p>
      </div>

      {finished ? null : (
        <Actions fill>
          <Pill
            tone="solid"
            size="lg"
            disabled={!running || finishing || disk.busy !== null}
            onClick={() => {
              void disk
                .finish()
                .then((guest) => {
                  if (guest.resized) {
                    showSuccessToast(
                      t("deviceInspector.disk.finished", {
                        value: formatBytes(
                          guest.data_bytes ?? pending.targetBytes,
                        ),
                      }),
                    );
                  }
                })
                .catch(() => {
                  // Rendered by the ErrorNote on this surface.
                });
            }}
          >
            {finishing
              ? t("deviceInspector.disk.finishing")
              : t("deviceInspector.disk.finish")}
          </Pill>

          {!running && !booting ? (
            <Pill
              tone="soft"
              size="lg"
              data-destructive=""
              disabled={disk.busy !== null}
              title={t("deviceInspector.disk.rollbackHint")}
              onClick={() => {
                void disk
                  .rollback()
                  .then(() =>
                    showSuccessToast(t("deviceInspector.disk.rolledBack")),
                  )
                  .catch(() => {
                    // Rendered by the ErrorNote on this surface.
                  });
              }}
            >
              {disk.busy === "rollback"
                ? t("deviceInspector.disk.rollingBack")
                : t("deviceInspector.disk.rollback")}
            </Pill>
          ) : null}
        </Actions>
      )}

      {!running && !booting && !finished ? (
        <Note className="px-1">
          {t("deviceInspector.disk.finishNeedsRunning", {
            name: device.display_name,
          })}{" "}
          {t("deviceInspector.disk.rollbackHint")}
        </Note>
      ) : null}

      {disk.guest && !disk.guest.resized ? (
        <Note tone="error" className="px-1">
          {disk.guest.detail}
        </Note>
      ) : null}
    </>
  );
}
