"use client";

import type { TFunction } from "i18next";
import { useEffect, useRef, useState } from "react";

import { Check } from "@/components/icons";
import { Meter, Ring } from "@/components/inspector/kit";
import { stampClock } from "@/components/inspector/ops/capture-section";
import { Shot } from "@/components/inspector/ops/parts";
import { Pill, Switch } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useDevices } from "@/hooks/use-devices";
import {
  announce,
  type BatchRun,
  cancelBatch,
  closeBatchReport,
  closeCheckpoint,
  closeContactSheet,
  closeWipe,
  dismissBatch,
  openBatchReport,
  useOps,
  useOpsRuntime,
} from "@/hooks/use-ops";
import { useSnapshots } from "@/hooks/use-snapshots";
import { formatBytes } from "@/lib/format";
import { useAnimatedNumber } from "@/lib/motion";
import { cn } from "@/lib/utils";
import type {
  FleetScreenshot,
  Screenshot,
  ScreenshotFailure,
} from "@/types/capture";
import type { BatchItem, BatchItemState } from "@/types/fleet";
import { QUICKBOOT_SNAPSHOT } from "@/types/snapshot";

/**
 * The always-mounted half of the ops surfaces.
 *
 * It owns three things a section screen cannot, because a section that is not
 * on screen is unmounted: the Tauri subscriptions, the batch ring in the status
 * bar, and the sheets a fleet-wide operation produces. It also carries the
 * app's only live region for device status, which moves stopped, booting,
 * running with nothing announcing it otherwise.
 *
 * Mounted as a status-bar item, so it lives inside the shell for the whole
 * session. Everything it draws there fits the bar's 32px; the sheets portal
 * to the body.
 */
export function OpsHost({ t }: { t: TFunction }) {
  useOpsRuntime();
  const batch = useOps((ops) => ops.batch);
  const batchReportOpen = useOps((ops) => ops.batchReportOpen);
  const fleetSet = useOps((ops) => ops.fleetSet);
  const contactSheetOpen = useOps((ops) => ops.contactSheetOpen);
  const announcement = useOps((ops) => ops.announcement);
  useStatusAnnouncer(t);
  useBatchAnnouncer(t);

  const batchDone = batch?.done ?? false;
  const batchId = batch?.batchId ?? null;

  // A finished batch says its piece and then gets out of the way; the report
  // stays reachable from the palette until another batch replaces it.
  useEffect(() => {
    if (!batchDone || batchReportOpen || batchId === null) return;
    const id = window.setTimeout(dismissBatch, 20000);
    return () => window.clearTimeout(id);
  }, [batchDone, batchId, batchReportOpen]);

  return (
    <>
      <span aria-live="polite" aria-atomic="true" className="sr-only">
        {announcement}
      </span>

      {batch ? <BatchSlot batch={batch} t={t} /> : null}

      <BatchReport
        batch={batch}
        open={batchReportOpen && batch !== null}
        t={t}
      />

      <ContactSheet
        set={fleetSet}
        open={contactSheetOpen && fleetSet !== null}
        t={t}
      />

      <WipeDialog t={t} />

      <CheckpointDialog t={t} />
    </>
  );
}

/* -------------------------------------------------------------------------
 * Factory reset
 * ---------------------------------------------------------------------- */

/**
 * The one confirmation for `wipe_device`, mounted here so the palette and the
 * section open the same sheet. A factory reset is armed, never silent: the
 * next start carries `-wipe-data`, and the Quick Boot state goes immediately so
 * the reset cannot appear to undo itself.
 */
function WipeDialog({ t }: { t: TFunction }) {
  const wipeTarget = useOps((ops) => ops.wipeTarget);
  const { refresh } = useShell();
  const snap = useSnapshots(wipeTarget);
  // The choice belongs to one device and one opening of the dialog.
  const [choice, setChoice] = useState<{ deviceId: string; on: boolean }>({
    deviceId: "",
    on: false,
  });
  const deleteNamed =
    wipeTarget !== null && choice.deviceId === wipeTarget.id && choice.on;
  const setDeleteNamed = (on: boolean) =>
    setChoice({ deviceId: wipeTarget?.id ?? "", on });

  const named = snap.snapshots.filter(
    (row) => !row.isQuickboot && row.name !== QUICKBOOT_SNAPSHOT,
  );

  return (
    <Dialog
      open={wipeTarget !== null}
      onOpenChange={(next) => {
        if (!next) {
          setChoice({ deviceId: "", on: false });
          closeWipe();
        }
      }}
    >
      <DialogContent>
        <DialogHeader>
          <DialogTitle>
            {t("ops.snapshots.wipeTitle", {
              name: wipeTarget?.display_name ?? "",
            })}
          </DialogTitle>
          <DialogDescription>{t("ops.snapshots.wipeBody")}</DialogDescription>
        </DialogHeader>

        {named.length > 0 ? (
          <div className="flex flex-col gap-2">
            <p className="text-muted text-sm text-pretty">
              {t("ops.snapshots.wipeKept", { count: named.length })}
            </p>
            <div className="flex min-h-12 items-center justify-between gap-3">
              <span className="text-ink text-base">
                {t("ops.snapshots.wipeDeleteNamed")}
              </span>
              <Switch
                checked={deleteNamed}
                onChange={setDeleteNamed}
                label={t("ops.snapshots.wipeDeleteNamed")}
              />
            </div>
          </div>
        ) : null}

        <DialogFooter className="flex-col-reverse items-stretch">
          <Pill
            tone="ghost"
            size="md"
            className="h-11 w-full"
            onClick={closeWipe}
          >
            {t("ops.common.cancel")}
          </Pill>
          <Pill
            tone="solid"
            size="lg"
            className="w-full"
            disabled={snap.busy === "wipe"}
            onClick={async () => {
              // A hidden switch never sends `true`.
              const report = await snap.factoryReset(
                deleteNamed && named.length > 0,
              );
              setChoice({ deviceId: "", on: false });
              closeWipe();
              if (report) {
                announce(t("ops.live.wipeArmed", { name: report.deviceName }));
                await refresh();
              }
            }}
          >
            {t("ops.snapshots.wipeConfirm")}
          </Pill>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

/* -------------------------------------------------------------------------
 * Checkpoint restore and delete
 * ---------------------------------------------------------------------- */

/**
 * The one confirmation for a checkpoint restore or delete. A restore replaces
 * the running state; a delete cannot be undone.
 */
function CheckpointDialog({ t }: { t: TFunction }) {
  const request = useOps((ops) => ops.checkpointRequest);
  const snap = useSnapshots(request?.device ?? null);
  const restore = request?.action === "restore";
  const label = request?.label ?? "";

  const confirm = async () => {
    if (!request) return;
    closeCheckpoint();
    if (request.action === "restore") {
      const ok = await snap.restore(request.name);
      if (ok) {
        announce(t("ops.live.snapshotRestored", { name: request.label }));
        // The landing beat is over once the node has answered.
        window.setTimeout(snap.settle, 1200);
      }
      return;
    }
    const ok = await snap.remove(request.name);
    if (ok) announce(t("ops.live.snapshotDeleted", { name: request.label }));
  };

  return (
    <Dialog
      open={request !== null}
      onOpenChange={(next) => {
        if (!next) closeCheckpoint();
      }}
    >
      <DialogContent>
        <DialogHeader>
          <DialogTitle>
            {restore
              ? t("ops.snapshots.restoreTitle", { name: label })
              : t("ops.snapshots.deleteTitle", { name: label })}
          </DialogTitle>
          <DialogDescription>
            {restore
              ? t("ops.snapshots.restoreBody", {
                  device: request?.device.display_name ?? "",
                })
              : t("ops.snapshots.deleteBody")}
          </DialogDescription>
        </DialogHeader>
        <DialogFooter className="flex-col-reverse items-stretch">
          <Pill
            tone="ghost"
            size="md"
            className="h-11 w-full"
            onClick={closeCheckpoint}
          >
            {t("ops.common.cancel")}
          </Pill>
          <Pill
            tone="solid"
            size="lg"
            className="w-full"
            onClick={() => void confirm()}
          >
            {restore
              ? t("ops.snapshots.restoreConfirm")
              : t("ops.snapshots.deleteConfirm")}
          </Pill>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

/* -------------------------------------------------------------------------
 * The status-bar ring
 * ---------------------------------------------------------------------- */

/**
 * A batch in one ring: the arc is the share of devices finished, the number in
 * it is how many are left. Once it is over the ring is full and holds a check,
 * or the count that failed. Nothing shows while no batch runs.
 */
function BatchSlot({ batch, t }: { batch: BatchRun; t: TFunction }) {
  const report = batch.report;
  const failed = report?.failed ?? countState(batch, "failed");
  const succeeded = report?.succeeded ?? countState(batch, "succeeded");
  const operation = t(`ops.batch.operation.${batch.kind}`);
  const fraction =
    batch.done || batch.total === 0
      ? batch.done
        ? 1
        : null
      : batch.finished / batch.total;

  const state = batch.done
    ? failed > 0
      ? t("ops.batch.outcome", { succeeded, failed })
      : t("ops.batch.outcomeClean", { succeeded })
    : `${batch.finished}/${batch.total}`;
  const label = `${operation} · ${state}. ${t("ops.batch.open")}`;

  return (
    <button
      type="button"
      onClick={openBatchReport}
      aria-label={label}
      title={label}
      className="pill text-ink hover:bg-raised relative grid size-8 place-items-center rounded-full"
    >
      <Ring value={fraction} size={28}>
        {batch.done ? (
          failed > 0 ? (
            failed
          ) : (
            <Check className="size-3" />
          )
        ) : (
          Math.max(0, batch.total - batch.finished)
        )}
      </Ring>
    </button>
  );
}

function countState(batch: BatchRun, state: BatchItemState): number {
  return Object.values(batch.items).filter((item) => item.state === state)
    .length;
}

/* -------------------------------------------------------------------------
 * The batch report
 * ---------------------------------------------------------------------- */

function BatchReport({
  batch,
  open,
  t,
}: {
  batch: BatchRun | null;
  open: boolean;
  t: TFunction;
}) {
  const rows: BatchItem[] = batch
    ? batch.order
        .map((id) => batch.items[id])
        .filter((item): item is BatchItem => item !== undefined)
    : [];
  const failed = rows.filter((row) => row.state === "failed").length;
  const succeeded = rows.filter((row) => row.state === "succeeded").length;
  const total = batch?.total ?? rows.length;
  // The count counts rather than jumps: it is the one number on this sheet
  // that changes while you watch it.
  const succeededText = useAnimatedNumber(succeeded);

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) closeBatchReport();
      }}
    >
      <DialogContent>
        <DialogHeader>
          <DialogTitle>
            {batch
              ? `${t(`ops.batch.operation.${batch.kind}`)} · ${total}`
              : t("ops.batch.title")}
          </DialogTitle>
          <DialogDescription>
            {batch?.done
              ? failed > 0
                ? t("ops.batch.partial", { failed, total })
                : t("ops.batch.allDone", { total })
              : t("ops.batch.running", { total })}
          </DialogDescription>
        </DialogHeader>

        {batch?.detail ? (
          <p className="font-data text-muted text-xs">
            {t("ops.batch.checkpointName", { name: batch.detail })}
          </p>
        ) : null}

        <div className="flex items-center gap-3">
          <Meter
            value={total > 0 ? (batch?.finished ?? 0) / total : null}
            label={t("ops.batch.title")}
            className="flex-1"
          />
          <span className="font-data text-ink shrink-0 text-sm" data-numeric>
            {succeededText}/{total}
          </span>
        </div>

        <ol className="flex max-h-[46dvh] flex-col overflow-y-auto">
          {rows.map((row, index) => (
            <BatchRow key={row.deviceId} item={row} index={index} t={t} />
          ))}
          {rows.length === 0 ? (
            <li className="text-muted flex min-h-12 items-center px-1 text-sm">
              {t("ops.common.reading")}
            </li>
          ) : null}
        </ol>

        {batch?.error ? (
          <p
            role="alert"
            className="text-xs text-pretty"
            style={{ color: "var(--error-ink)" }}
          >
            {batch.error}
          </p>
        ) : null}

        <DialogFooter>
          {batch && !batch.done ? (
            <Pill
              tone="ghost"
              size="md"
              data-destructive=""
              className="h-11 w-full"
              onClick={() => void cancelBatch(batch.batchId)}
              disabled={batch.cancelling}
            >
              {t("ops.batch.cancel")}
            </Pill>
          ) : (
            <Pill
              tone="soft"
              size="md"
              className="h-11 w-full"
              onClick={closeBatchReport}
            >
              {t("ops.common.close")}
            </Pill>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

/** A batch row's state by form: done is a disc, failed is struck, waiting a ring. */
function StateMark({ state }: { state: BatchItemState }) {
  return (
    <svg
      viewBox="0 0 14 14"
      className="text-ink size-3.5 shrink-0 overflow-visible"
      aria-hidden="true"
    >
      {state === "succeeded" ? (
        <circle cx="7" cy="7" r="5" fill="currentColor" />
      ) : (
        <circle
          cx="7"
          cy="7"
          r="4.25"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.5"
          strokeDasharray={state === "running" ? "2.4 2" : undefined}
          opacity={state === "pending" || state === "skipped" ? 0.55 : 1}
        />
      )}
      {state === "failed" || state === "cancelled" ? (
        <path
          d="M2 12 12 2"
          stroke="currentColor"
          strokeWidth="1.5"
          strokeLinecap="round"
        />
      ) : null}
    </svg>
  );
}

function BatchRow({
  item,
  index,
  t,
}: {
  item: BatchItem;
  index: number;
  t: TFunction;
}) {
  return (
    <li
      className="sec-arrive flex min-h-12 items-center gap-3 px-1 py-2"
      style={{ "--i": Math.min(index, 8) } as React.CSSProperties}
    >
      <StateMark state={item.state} />
      <span className="flex min-w-0 flex-1 flex-col">
        <span title={item.displayName} className="text-ink truncate text-base">
          {item.displayName}
        </span>
        {item.message ? (
          <span className="text-muted text-xs text-pretty">{item.message}</span>
        ) : null}
      </span>
      <span
        className={cn(
          "shrink-0 text-xs",
          item.state === "failed" || item.state === "running"
            ? "text-ink"
            : "text-muted",
        )}
      >
        {t(`ops.batch.state.${item.state}`)}
      </span>
    </li>
  );
}

/* -------------------------------------------------------------------------
 * The fleet contact sheet
 * ---------------------------------------------------------------------- */

function ContactSheet({
  set,
  open,
  t,
}: {
  set: FleetScreenshot | null;
  open: boolean;
  t: TFunction;
}) {
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) closeContactSheet();
      }}
    >
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{t("ops.capture.fleetTitle")}</DialogTitle>
          <DialogDescription>
            {set
              ? t("ops.capture.fleetSubtitle", {
                  shots: set.shots.length,
                  attempted: set.attempted,
                  time: stampClock(set.capturedAt),
                })
              : null}
          </DialogDescription>
        </DialogHeader>

        {set && set.shots.length === 0 ? (
          <p className="text-muted text-sm">{t("ops.capture.fleetEmpty")}</p>
        ) : null}

        {set && set.shots.length > 0 ? (
          <div className="-mx-1 grid max-h-[52dvh] grid-cols-[repeat(auto-fill,minmax(6.5rem,1fr))] gap-3 overflow-y-auto px-1 pb-1">
            {set.shots.map((shot, index) => (
              <Plate key={shot.deviceId} shot={shot} index={index} t={t} />
            ))}
          </div>
        ) : null}

        {set && set.failures.length > 0 ? (
          <div className="flex flex-col gap-1">
            <p className="text-xs" style={{ color: "var(--error-ink)" }}>
              {t("ops.capture.fleetFailures", { count: set.failures.length })}
            </p>
            {set.failures.map((failure: ScreenshotFailure) => (
              <p
                key={failure.deviceId}
                className="text-muted text-xs text-pretty"
              >
                <span className="text-ink">{failure.deviceLabel}</span>{" "}
                {failure.error.message}
              </p>
            ))}
          </div>
        ) : null}

        {set ? (
          <p className="text-muted text-xs break-all">
            <span>{t("ops.capture.fleetDirectory")}</span>{" "}
            <span className="font-data">{set.directory}</span>
          </p>
        ) : null}

        <DialogFooter>
          <Pill
            tone="soft"
            size="md"
            className="h-11 w-full"
            onClick={closeContactSheet}
          >
            {t("ops.common.close")}
          </Pill>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

/** One device's plate in the contact sheet: its screen in a phone frame. */
function Plate({
  shot,
  index,
  t,
}: {
  shot: Screenshot;
  index: number;
  t: TFunction;
}) {
  const ratio =
    shot.width && shot.height ? shot.width / shot.height : 1080 / 2400;
  const dims =
    shot.width && shot.height
      ? t("ops.capture.dimensions", { width: shot.width, height: shot.height })
      : null;

  return (
    <figure
      className="sec-arrive m-0 flex min-w-0 flex-col gap-1.5"
      style={{ "--i": Math.min(index, 8) } as React.CSSProperties}
    >
      <span
        className="relative mx-auto block w-full overflow-hidden rounded-xl bg-black"
        style={{ aspectRatio: `${ratio}` }}
      >
        <Shot
          source={shot.thumbnailUrl}
          alt={shot.deviceLabel}
          fallback={t("ops.capture.noPreview")}
          fit="contain"
        />
      </span>
      <figcaption className="flex min-w-0 flex-col">
        <span title={shot.deviceLabel} className="text-ink truncate text-xs">
          {shot.deviceLabel}
        </span>
        <span
          title={shot.path ?? undefined}
          className="font-data text-muted truncate text-xs"
        >
          {[dims, formatBytes(shot.bytes)].filter(Boolean).join(" · ")}
        </span>
      </figcaption>
    </figure>
  );
}

/* -------------------------------------------------------------------------
 * Live region feeders
 * ---------------------------------------------------------------------- */

/**
 * Device status has never been announced. It is announced here, aggregated over
 * a short window so a fleet of thirty booting at once is one sentence rather
 * than thirty interruptions.
 */
function useStatusAnnouncer(t: TFunction) {
  const devices = useDevices();
  const previous = useRef(new Map<string, string>());
  const pending = useRef<Array<{ name: string; status: string }>>([]);
  const timer = useRef<number | null>(null);

  useEffect(() => {
    const changes: Array<{ name: string; status: string }> = [];
    for (const device of devices) {
      const before = previous.current.get(device.id);
      if (before !== undefined && before !== device.status) {
        changes.push({ name: device.display_name, status: device.status });
      }
      previous.current.set(device.id, device.status);
    }
    if (changes.length === 0) return;

    pending.current.push(...changes);
    if (timer.current !== null) return;
    timer.current = window.setTimeout(() => {
      const batch = pending.current;
      pending.current = [];
      timer.current = null;
      if (batch.length === 0) return;

      const byStatus = new Map<string, string[]>();
      for (const change of batch) {
        const names = byStatus.get(change.status) ?? [];
        names.push(change.name);
        byStatus.set(change.status, names);
      }
      const parts: string[] = [];
      for (const [status, names] of byStatus) {
        parts.push(
          names.length === 1
            ? t(`ops.live.status.${status}`, { name: names[0] })
            : t(`ops.live.statusMany.${status}`, { count: names.length }),
        );
      }
      announce(parts.join(" "));
    }, 900);
  }, [devices, t]);

  useEffect(
    () => () => {
      if (timer.current !== null) window.clearTimeout(timer.current);
    },
    [],
  );
}

/** One sentence when a batch finishes, whatever surface started it. */
function useBatchAnnouncer(t: TFunction) {
  const batch = useOps((ops) => ops.batch);
  const announced = useRef<string | null>(null);
  const done = batch?.done ?? false;
  const id = batch?.batchId ?? null;
  const kind = batch?.kind ?? null;
  const succeeded = batch?.report?.succeeded ?? 0;
  const failed = batch?.report?.failed ?? 0;

  useEffect(() => {
    if (!done || id === null || kind === null || id === announced.current) {
      return;
    }
    announced.current = id;
    announce(
      t("ops.live.batchDone", {
        operation: t(`ops.batch.operation.${kind}`),
        succeeded,
        failed,
      }),
    );
  }, [done, id, kind, succeeded, failed, t]);
}
