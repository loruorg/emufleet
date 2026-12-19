"use client";

import { open, save } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import type { TFunction } from "i18next";
import { useId, useState } from "react";

import { Download, Restart, Trash } from "@/components/icons";
import {
  Actions,
  Body,
  Caption,
  Field,
  Meter,
  TextInput,
} from "@/components/inspector/kit";
import {
  Node,
  type NodeForm,
  Spine,
  SpineItem,
} from "@/components/inspector/ops/parts";
import { Pill, RoundButton } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Failure, Note, Waiting } from "@/components/ui/states";
import {
  announce,
  describeError,
  requestCheckpoint,
  requestWipe,
} from "@/hooks/use-ops";
import {
  cancelTransferFor,
  dismissTransferFor,
  exportSnapshotFor,
  importArchiveFor,
  inspectArchive,
  type Transfer,
  useSnapshots,
} from "@/hooks/use-snapshots";
import { formatBytes, formatDate, NO_VALUE } from "@/lib/format";
import { cn } from "@/lib/utils";
import type { Device } from "@/types/device";
import {
  type ArchiveInspection,
  type BootPolicy,
  isLoadable,
  type Mismatch,
  QUICKBOOT_SNAPSHOT,
  SNAPSHOT_ARCHIVE_EXTENSION,
  type Snapshot,
  snapshotBytes,
} from "@/types/snapshot";

/**
 * Checkpoints, and the boot policy that points at one.
 *
 * The timeline is the control. Newest at the top, down to the cold boot every
 * device starts from: Quick Boot (rewritten at every exit), the named
 * checkpoints newest first, then cold. Tapping an item makes it the next
 * start, and the node it lands on gains a ring. Restore and delete ask first.
 *
 * A checkpoint exports to one file with its device's disks, because its disk
 * state lives there. An import makes a new device from such a file.
 *
 * A device running read-only is offered no snapshot control at all, because the
 * emulator answers every one of them with `KO`. The section says so in place of
 * the controls.
 */

/* -------------------------------------------------------------------------
 * Row summary
 * ---------------------------------------------------------------------- */

export function SnapshotSummary({
  device,
  t,
}: {
  device: Device;
  t: TFunction;
}) {
  const { snapshots, loading, error } = useSnapshots(device);
  const named = snapshots.filter(
    (row) => !row.isQuickboot && row.name !== QUICKBOOT_SNAPSHOT,
  ).length;

  if (loading) return <span>{NO_VALUE}</span>;
  if (error && snapshots.length === 0)
    return <span>{t("ops.snapshots.summaryError")}</span>;
  if (named === 0) return <span>{t("ops.common.none")}</span>;
  return (
    <span key={named} className="tick-in inline-block">
      {t("ops.snapshots.summary", { count: named })}
    </span>
  );
}

/* -------------------------------------------------------------------------
 * Body
 * ---------------------------------------------------------------------- */

type Entry =
  | { kind: "cold"; key: string }
  | { kind: "quick"; key: string; snapshot: Snapshot | null }
  | { kind: "named"; key: string; snapshot: Snapshot };

/** Newest first: Quick Boot, the named checkpoints, then cold at the root. */
function buildEntries(snapshots: Snapshot[]): Entry[] {
  const quick =
    snapshots.find(
      (row) => row.isQuickboot || row.name === QUICKBOOT_SNAPSHOT,
    ) ?? null;
  const named = snapshots
    .filter((row) => row !== quick)
    .sort((a, b) => (b.createdAt ?? "").localeCompare(a.createdAt ?? ""));

  return [
    { kind: "quick", key: "::quick", snapshot: quick },
    ...named.map<Entry>((snapshot) => ({
      kind: "named",
      key: snapshot.name,
      snapshot,
    })),
    { kind: "cold", key: "::cold" },
  ];
}

export function SnapshotsBody({ device, t }: { device: Device; t: TFunction }) {
  const snap = useSnapshots(device);
  const { refresh } = useShell();
  const [name, setName] = useState("");
  const [inspection, setInspection] = useState<{
    archive: string;
    result: ArchiveInspection;
  } | null>(null);
  const [inspectError, setInspectError] = useState<string | null>(null);
  const fieldId = useId();

  const policy = snap.policy;
  const running = device.status === "running";
  const stopped = device.status === "stopped";
  const transferring =
    snap.transfer !== null &&
    (snap.transfer.state === "running" || snap.transfer.state === "cancelling");
  const entries = buildEntries(snap.snapshots);
  const named = entries.filter((entry) => entry.kind === "named");

  // The one hard constraint, stated where the controls would have been.
  if (policy && !policy.availability.available) {
    return (
      <Body>
        <div className="flex flex-col gap-1.5">
          <p className="text-ink text-base font-medium">
            {t("ops.snapshots.readOnlyTitle")}
          </p>
          <p className="text-muted text-sm text-pretty">
            {t("ops.snapshots.readOnlyBody")}
          </p>
        </div>
      </Body>
    );
  }

  if (snap.loading) {
    return (
      <Body>
        <Waiting>{t("ops.snapshots.loading")}</Waiting>
      </Body>
    );
  }

  if (snap.error && snap.snapshots.length === 0 && !policy) {
    return (
      <Body>
        <Failure
          title={t("ops.snapshots.errorTitle")}
          detail={snap.error}
          action={t("ops.common.retry")}
          onAction={snap.reload}
        />
      </Body>
    );
  }

  const current: BootPolicy = policy?.plan.effective ?? { mode: "coldBoot" };
  const requested: BootPolicy = policy?.policy ?? { mode: "coldBoot" };
  const consequence =
    current.mode === "namedSnapshot"
      ? t("ops.snapshots.consequence.namedSnapshot", { name: current.name })
      : t(`ops.snapshots.consequence.${current.mode}`);

  const trimmed = name.trim();
  const taken = snap.snapshots.some((row) => row.name === trimmed);
  const malformed =
    trimmed.length > 0 &&
    (trimmed.includes("/") ||
      trimmed.includes("\\") ||
      trimmed.includes("..") ||
      trimmed.startsWith("-") ||
      trimmed.length > 128);
  const nameError = taken
    ? t("ops.snapshots.nameTaken", { name: trimmed })
    : malformed
      ? t("ops.snapshots.nameRules")
      : null;

  const isSource = (entry: Entry): boolean => {
    if (entry.kind === "cold") return requested.mode === "coldBoot";
    if (entry.kind === "quick") return requested.mode === "quickBoot";
    return (
      requested.mode === "namedSnapshot" &&
      requested.name === entry.snapshot.name
    );
  };

  const choose = async (entry: Entry) => {
    const next: BootPolicy =
      entry.kind === "cold"
        ? { mode: "coldBoot" }
        : entry.kind === "quick"
          ? { mode: "quickBoot" }
          : { mode: "namedSnapshot", name: entry.snapshot.name };
    const ok = await snap.choose(next);
    if (ok) {
      announce(
        t("ops.live.policySet", {
          mode:
            next.mode === "namedSnapshot"
              ? next.name
              : t(`ops.snapshots.${next.mode}`),
        }),
      );
    }
  };

  const saveCheckpoint = async () => {
    if (!trimmed || taken || malformed) return;
    const saved = await snap.save(trimmed);
    if (saved) {
      setName("");
      announce(t("ops.live.snapshotSaved", { name: saved.name }));
      // The landing beat is over once the row has arrived; clearing it stops a
      // later re-render from replaying the entrance.
      window.setTimeout(snap.settle, 1200);
    }
  };

  const exportCheckpoint = async (snapshotName: string) => {
    const destination = await save({
      defaultPath: `${device.display_name} ${snapshotName}.${SNAPSHOT_ARCHIVE_EXTENSION}`,
      filters: [
        {
          name: t("ops.snapshots.archiveKind"),
          extensions: [SNAPSHOT_ARCHIVE_EXTENSION],
        },
      ],
    });
    if (!destination) return;
    const ok = await exportSnapshotFor(device.id, snapshotName, destination);
    if (ok) announce(t("ops.live.snapshotExported", { name: snapshotName }));
  };

  const chooseArchive = async () => {
    setInspectError(null);
    const archive = await open({
      multiple: false,
      directory: false,
      filters: [
        {
          name: t("ops.snapshots.archiveKind"),
          extensions: [SNAPSHOT_ARCHIVE_EXTENSION],
        },
      ],
    });
    if (typeof archive !== "string") return;
    try {
      setInspection({ archive, result: await inspectArchive(archive) });
    } catch (error) {
      setInspectError(describeError(error));
    }
  };

  const armed = snap.wipe?.pending || device.pending_wipe;

  return (
    <Body>
      <Spine label={t("ops.snapshots.title")}>
        {entries.map((entry, index) => (
          <CheckpointItem
            key={entry.key}
            index={index}
            entry={entry}
            source={isSource(entry)}
            device={device}
            t={t}
            busy={snap.busy}
            exporting={transferring}
            justRestored={
              entry.kind !== "cold" &&
              snap.lastRestored ===
                (entry.kind === "quick"
                  ? QUICKBOOT_SNAPSHOT
                  : entry.snapshot.name)
            }
            onChoose={() => void choose(entry)}
            onRestore={(snapshotName, label) =>
              requestCheckpoint({
                device,
                action: "restore",
                name: snapshotName,
                label,
              })
            }
            onDelete={(snapshotName, label) =>
              requestCheckpoint({
                device,
                action: "delete",
                name: snapshotName,
                label,
              })
            }
            onExport={(snapshotName) => void exportCheckpoint(snapshotName)}
          />
        ))}
      </Spine>

      <div className="flex flex-col gap-1.5 px-1">
        <Note>{consequence}</Note>
        {policy?.plan.downgradedBecause ? (
          <Note tone="ink">
            {t(`ops.snapshots.downgrade.${policy.plan.downgradedBecause}`)}
          </Note>
        ) : null}
        {named.length === 0 ? (
          <Note>{t("ops.snapshots.emptyHint")}</Note>
        ) : null}
      </div>

      <div className="flex flex-col gap-3">
        <Field
          label={t("ops.snapshots.saveLabel")}
          htmlFor={fieldId}
          error={running ? nameError : null}
          hint={running ? undefined : t("ops.snapshots.needsRunning")}
        >
          <TextInput
            id={fieldId}
            value={name}
            onChange={(event) => setName(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter") void saveCheckpoint();
            }}
            disabled={!running || snap.busy === "save"}
            maxLength={128}
            placeholder={t("ops.snapshots.savePlaceholder")}
            aria-invalid={nameError !== null || undefined}
            autoComplete="off"
            spellCheck={false}
          />
        </Field>
        <Actions fill>
          <Pill
            tone="solid"
            size="lg"
            onClick={() => void saveCheckpoint()}
            disabled={
              !running || !trimmed || taken || malformed || snap.busy === "save"
            }
          >
            {snap.busy === "save"
              ? t("ops.snapshots.saving")
              : t("ops.snapshots.save")}
          </Pill>
        </Actions>
      </div>

      {snap.error ? (
        <p
          role="alert"
          className="px-1 text-xs text-pretty"
          style={{ color: "var(--error-ink)" }}
        >
          {snap.error}
        </p>
      ) : null}

      <div className="flex flex-col gap-2">
        <Caption>{t("ops.snapshots.transferTitle")}</Caption>
        <p className="text-muted px-1 text-xs text-pretty">
          {stopped
            ? t("ops.snapshots.transferBody")
            : t("ops.snapshots.exportNeedsStopped")}
        </p>
        {snap.transfer ? (
          <TransferView
            transfer={snap.transfer}
            onCancel={() => void cancelTransferFor(device.id)}
            onDismiss={() => dismissTransferFor(device.id)}
            t={t}
          />
        ) : null}
        <Actions fill>
          <Pill
            tone="soft"
            size="md"
            className="h-11"
            disabled={transferring}
            onClick={() => void chooseArchive()}
          >
            {t("ops.snapshots.import")}
          </Pill>
        </Actions>
        {inspectError ? (
          <Failure
            title={t("ops.snapshots.importFailed")}
            detail={inspectError}
          />
        ) : null}
      </div>

      <div className="flex flex-col gap-2">
        <Caption>{t("ops.snapshots.wipe")}</Caption>
        <p className="text-muted px-1 text-xs text-pretty">
          {armed
            ? t("ops.snapshots.wipeArmed")
            : device.status !== "stopped"
              ? t("ops.snapshots.wipeNeedsStopped")
              : t("ops.snapshots.wipeBody")}
        </p>
        <Actions>
          <Pill
            tone="ghost"
            size="md"
            data-destructive=""
            className="h-11"
            disabled={device.status !== "stopped" || snap.busy === "wipe"}
            onClick={() => requestWipe(device)}
          >
            <Trash className="size-[18px]" />
            {t("ops.snapshots.wipe")}
          </Pill>
        </Actions>
      </div>

      <ImportDialog
        inspection={inspection}
        onClose={() => setInspection(null)}
        onImport={async (archive, displayName) => {
          setInspection(null);
          const report = await importArchiveFor(
            device.id,
            archive,
            displayName,
          );
          if (report) {
            await refresh();
            announce(
              t("ops.live.snapshotImported", {
                name: report.device.display_name,
              }),
            );
          }
        }}
        t={t}
      />
    </Body>
  );
}

/* -------------------------------------------------------------------------
 * One item of the timeline
 * ---------------------------------------------------------------------- */

/** What the node says: a disc can be restored, anything else cannot. */
function formOf(entry: Entry): NodeForm {
  if (entry.kind === "cold") return "ring";
  const snapshot = entry.snapshot;
  if (!snapshot) return "dashed";
  if (!isLoadable(snapshot)) return "struck";
  if (snapshot.source === "console") return "dashed";
  return "disc";
}

function CheckpointItem({
  entry,
  index,
  source,
  device,
  t,
  busy,
  exporting,
  justRestored,
  onChoose,
  onRestore,
  onDelete,
  onExport,
}: {
  entry: Entry;
  index: number;
  source: boolean;
  device: Device;
  t: TFunction;
  busy: string | null;
  exporting: boolean;
  justRestored: boolean;
  onChoose: () => void;
  onRestore: (name: string, label: string) => void;
  onDelete: (name: string, label: string) => void;
  onExport: (name: string) => void;
}) {
  const snapshot = entry.kind === "cold" ? null : entry.snapshot;
  const label =
    entry.kind === "cold"
      ? t("ops.snapshots.coldBoot")
      : entry.kind === "quick"
        ? t("ops.snapshots.quickBoot")
        : entry.snapshot.name;

  const restoring = snapshot ? busy === `load:${snapshot.name}` : false;
  const deleting = snapshot ? busy === `delete:${snapshot.name}` : false;
  const running = device.status === "running";
  const stopped = device.status === "stopped";
  const restorable =
    snapshot !== null && isLoadable(snapshot) && snapshot.source !== "console";
  const bytes = snapshot ? snapshotBytes(snapshot) : null;
  const meta = snapshot
    ? [
        bytes !== null ? formatBytes(bytes) : null,
        snapshot.createdAt ? formatDate(snapshot.createdAt) : null,
      ]
        .filter(Boolean)
        .join(" · ")
    : null;
  const note =
    entry.kind === "quick" && !snapshot
      ? t("ops.snapshots.quickBootMissing")
      : snapshot?.hasRam === false
        ? t("ops.snapshots.noRam")
        : snapshot?.hasDiskState === false
          ? t("ops.snapshots.noDiskState")
          : snapshot?.source === "console"
            ? t("ops.snapshots.consoleOnly")
            : null;

  return (
    <SpineItem
      index={index}
      node={
        <Node
          form={formOf(entry)}
          marked={source}
          fresh={justRestored}
          large={entry.kind === "cold"}
        />
      }
    >
      <button
        type="button"
        onClick={onChoose}
        aria-pressed={source}
        aria-label={t("ops.snapshots.bootFrom", { name: label })}
        className="ops-choose flex min-h-14 min-w-0 flex-1 flex-col justify-center rounded-xl py-2 pr-2 text-left outline-none"
      >
        <span
          title={label}
          className={cn(
            "truncate text-base leading-5",
            snapshot || entry.kind === "cold" ? "text-ink" : "text-muted",
          )}
        >
          {label}
        </span>
        {source || meta ? (
          <span className="mt-0.5 flex min-w-0 items-baseline gap-1.5 text-xs">
            {source ? (
              <span className="text-ink shrink-0 font-medium">
                {t("ops.snapshots.bootSource")}
              </span>
            ) : null}
            {source && meta ? (
              <span aria-hidden="true" className="text-faint">
                ·
              </span>
            ) : null}
            {meta ? (
              <span className="font-data text-muted min-w-0 truncate">
                {meta}
              </span>
            ) : null}
          </span>
        ) : null}
        {note ? (
          <span
            className="mt-0.5 text-xs text-pretty"
            style={{
              color:
                snapshot && !isLoadable(snapshot)
                  ? "var(--error-ink)"
                  : "var(--muted)",
            }}
          >
            {note}
          </span>
        ) : null}
        {restoring ? (
          <Meter
            value={null}
            label={t("ops.snapshots.restore", { name: label })}
            className="mt-2"
          />
        ) : null}
      </button>

      {snapshot ? (
        <>
          <RoundButton
            label={t("ops.snapshots.restore", { name: label })}
            disabled={!running || !restorable || restoring || deleting}
            onClick={() => onRestore(snapshot.name, label)}
            className="size-11 shrink-0 disabled:opacity-(--disabled)"
          >
            <Restart className="size-5" />
          </RoundButton>
          <RoundButton
            label={t("ops.snapshots.export", { name: label })}
            disabled={!stopped || !restorable || exporting || deleting}
            onClick={() => onExport(snapshot.name)}
            className="size-11 shrink-0 disabled:opacity-(--disabled)"
          >
            <Download className="size-5" />
          </RoundButton>
          <RoundButton
            label={t("ops.snapshots.delete", { name: label })}
            data-destructive=""
            disabled={deleting || restoring}
            onClick={() => onDelete(snapshot.name, label)}
            className="text-muted size-11 shrink-0 disabled:opacity-(--disabled)"
          >
            <Trash className="size-5" />
          </RoundButton>
        </>
      ) : null}
    </SpineItem>
  );
}

/* -------------------------------------------------------------------------
 * Export and import
 * ---------------------------------------------------------------------- */

function mismatchText(mismatch: Mismatch, t: TFunction): string {
  switch (mismatch.field) {
    case "format":
      return mismatch.found === 1
        ? t("ops.snapshots.mismatch.oldFormat")
        : t("ops.snapshots.mismatch.format", { found: mismatch.found });
    case "systemImage":
      return t("ops.snapshots.mismatch.systemImage", { path: mismatch.path });
    case "noSdk":
      return t("ops.snapshots.mismatch.noSdk");
    case "emulator":
      return t("ops.snapshots.mismatch.emulator", {
        expected: mismatch.expected,
        found: mismatch.found,
      });
  }
}

function ImportDialog({
  inspection,
  onClose,
  onImport,
  t,
}: {
  inspection: { archive: string; result: ArchiveInspection } | null;
  onClose: () => void;
  onImport: (archive: string, displayName: string | null) => void;
  t: TFunction;
}) {
  const [typed, setTyped] = useState<{ archive: string; name: string } | null>(
    null,
  );
  const fieldId = useId();
  const result = inspection?.result ?? null;
  const archive = inspection?.archive ?? "";
  const name =
    typed && typed.archive === archive
      ? typed.name
      : (result?.suggestedName ?? "");
  const compatible = result?.compatibility.compatible ?? false;

  return (
    <Dialog
      open={inspection !== null}
      onOpenChange={(next) => {
        if (!next) {
          setTyped(null);
          onClose();
        }
      }}
    >
      <DialogContent>
        <DialogHeader>
          <DialogTitle>
            {t("ops.snapshots.importTitle", {
              name: result?.manifest.snapshotName ?? "",
            })}
          </DialogTitle>
          <DialogDescription>
            {result
              ? t("ops.snapshots.importBody", {
                  device: result.manifest.sourceDevice,
                  size: formatBytes(result.manifest.totalBytes),
                })
              : null}
          </DialogDescription>
        </DialogHeader>

        {result ? (
          <div className="flex flex-col gap-3">
            {result.compatibility.blocking.map((mismatch) => (
              <Note key={mismatch.field} tone="error">
                {mismatchText(mismatch, t)}
              </Note>
            ))}
            {result.compatibility.warnings.map((mismatch) => (
              <Note key={mismatch.field} tone="ink">
                {mismatchText(mismatch, t)}
              </Note>
            ))}
            {compatible ? (
              <Field label={t("ops.snapshots.importName")} htmlFor={fieldId}>
                <TextInput
                  id={fieldId}
                  value={name}
                  maxLength={100}
                  onChange={(event) =>
                    setTyped({ archive, name: event.target.value })
                  }
                  autoComplete="off"
                  spellCheck={false}
                />
              </Field>
            ) : null}
          </div>
        ) : null}

        <DialogFooter className="flex-col-reverse items-stretch">
          <Pill
            tone="ghost"
            size="md"
            className="h-11 w-full"
            onClick={onClose}
          >
            {t("ops.common.cancel")}
          </Pill>
          <Pill
            tone="solid"
            size="lg"
            className="w-full"
            disabled={!compatible}
            onClick={() => {
              setTyped(null);
              onImport(archive, name.trim() || null);
            }}
          >
            {t("ops.snapshots.importConfirm")}
          </Pill>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function TransferView({
  transfer,
  onCancel,
  onDismiss,
  t,
}: {
  transfer: Transfer;
  onCancel: () => void;
  onDismiss: () => void;
  t: TFunction;
}) {
  const { openDevice, refresh } = useShell();

  if ("job" in transfer) {
    const fraction =
      transfer.totalBytes > 0 ? transfer.doneBytes / transfer.totalBytes : null;
    const label =
      transfer.kind === "export"
        ? t("ops.snapshots.exporting", { name: transfer.name })
        : t("ops.snapshots.importing");
    return (
      <div className="flex flex-col gap-2">
        <div className="flex items-baseline justify-between gap-3 px-1">
          <span className="text-ink text-sm font-medium">{label}</span>
          <span className="font-data text-muted text-xs" data-numeric>
            {transfer.totalBytes > 0
              ? `${formatBytes(transfer.doneBytes)} / ${formatBytes(transfer.totalBytes)}`
              : NO_VALUE}
          </span>
        </div>
        <Meter value={fraction} label={label} />
        <Actions fill>
          <Pill
            tone="ghost"
            size="md"
            data-destructive=""
            className="h-11"
            disabled={transfer.state === "cancelling"}
            onClick={onCancel}
          >
            {transfer.state === "cancelling"
              ? t("ops.snapshots.cancelling")
              : t("ops.snapshots.cancelTransfer")}
          </Pill>
        </Actions>
      </div>
    );
  }

  if (transfer.state === "failed") {
    return (
      <Failure
        title={
          transfer.kind === "export"
            ? t("ops.snapshots.exportFailed")
            : t("ops.snapshots.importFailed")
        }
        detail={transfer.message}
        action={t("ops.common.close")}
        onAction={onDismiss}
      />
    );
  }

  if (transfer.kind === "export") {
    return (
      <div className="flex flex-col gap-2">
        <Note tone="ink" className="px-1">
          {t("ops.snapshots.exported", {
            name: transfer.manifest.snapshotName,
            size: formatBytes(transfer.manifest.totalBytes),
          })}
        </Note>
        <p
          title={transfer.path}
          className="font-data text-muted px-1 text-xs break-all"
        >
          {transfer.path}
        </p>
        <Actions fill>
          <Pill
            tone="soft"
            size="md"
            className="h-11"
            onClick={() => void revealItemInDir(transfer.path)}
          >
            {t("ops.capture.reveal")}
          </Pill>
          <Pill tone="ghost" size="md" className="h-11" onClick={onDismiss}>
            {t("ops.common.close")}
          </Pill>
        </Actions>
      </div>
    );
  }

  const { report } = transfer;
  const verdict = report.verified;
  return (
    <div className="flex flex-col gap-2">
      <Note tone="ink" className="px-1">
        {t("ops.snapshots.imported", { name: report.device.display_name })}
      </Note>
      <Note className="px-1">
        {verdict?.verdict === "yes"
          ? t("ops.snapshots.importLoads", { name: report.snapshot.name })
          : t("ops.snapshots.importColdBoots", {
              reason: verdict?.reason ?? t("ops.snapshots.importNoCheck"),
            })}
      </Note>
      <Actions fill>
        <Pill
          tone="soft"
          size="md"
          className="h-11"
          onClick={async () => {
            onDismiss();
            await refresh();
            openDevice(report.device.id);
          }}
        >
          {t("ops.snapshots.openImported")}
        </Pill>
        <Pill tone="ghost" size="md" className="h-11" onClick={onDismiss}>
          {t("ops.common.close")}
        </Pill>
      </Actions>
    </div>
  );
}
