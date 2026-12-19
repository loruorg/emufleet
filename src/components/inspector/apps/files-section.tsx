"use client";

/**
 * Host ↔ guest file transfer.
 *
 * Three verbs, one pair of paths. Push and pull are single files or folders;
 * sync mirrors a host folder onto the device and only sends what actually
 * changed, which is the one that earns its place in a test loop. Under them,
 * the device's own folders as rows, so the device path is picked rather than
 * remembered. The host path comes from the system's file dialog or is typed.
 *
 * Push and pull never replace a file without a yes: the backend answers
 * `exists`, and the section asks in place. A path from the save dialog is
 * already confirmed there.
 *
 * The run state is a module store keyed by device, not component state: a
 * folder sync takes minutes and the screen it was started from can be left
 * the moment it starts. Losing the report because somebody went back would be
 * the same class of bug as swallowing an error.
 */

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { TFunction } from "i18next";
import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";

import { Icon } from "@/components/icons";
import {
  chooseHostPath,
  chooseSavePath,
} from "@/components/inspector/apps/dialogs";
import {
  Announce,
  PathField,
  ReadState,
  SwitchRow,
  Verdict,
} from "@/components/inspector/apps/parts";
import { VirtualList } from "@/components/inspector/apps/virtual-list";
import {
  Actions,
  Body,
  Caption,
  Meter,
  Rows,
} from "@/components/inspector/kit";
import { Pill, RoundButton } from "@/components/phone/screen";
import { Waiting } from "@/components/ui/states";
import { formatBytes } from "@/lib/format";
import { useAnimatedNumber } from "@/lib/motion";
import { cn } from "@/lib/utils";
import {
  type FolderEntry,
  type Listing,
  SYNC_PROGRESS_EVENT,
  type SyncProgress,
  type SyncReport,
  TRANSFER_PROGRESS_EVENT,
  type TransferProgress,
  type TransferReport,
  type TransferResult,
} from "@/types/apps";
import type { Device } from "@/types/device";

type Verb = "push" | "pull" | "sync" | "preview";

interface TransferState {
  verb: Verb | null;
  running: boolean;
  /** Per file, for a sync. */
  progress: SyncProgress | null;
  /** Bytes, for a push or a pull. */
  bytes: TransferProgress | null;
  transfer: TransferReport | null;
  sync: SyncReport | null;
  error: string | null;
  /** A push or pull that stopped at a file that exists, waiting for a yes. */
  conflict: { verb: "push" | "pull"; path: string } | null;
  stopped: boolean;
}

const BLANK: TransferState = {
  verb: null,
  running: false,
  progress: null,
  bytes: null,
  transfer: null,
  sync: null,
  error: null,
  conflict: null,
  stopped: false,
};

const states = new Map<string, TransferState>();
const listeners = new Set<() => void>();
let wired = false;

function emit() {
  for (const listener of listeners) listener();
}

function patch(deviceId: string, next: Partial<TransferState>) {
  states.set(deviceId, { ...(states.get(deviceId) ?? BLANK), ...next });
  emit();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

async function wire() {
  if (wired) return;
  wired = true;
  await Promise.all([
    listen<SyncProgress>(SYNC_PROGRESS_EVENT, (event) => {
      patch(event.payload.device_id, { progress: event.payload });
    }),
    listen<TransferProgress>(TRANSFER_PROGRESS_EVENT, (event) => {
      if (states.get(event.payload.device_id)?.running) {
        patch(event.payload.device_id, { bytes: event.payload });
      }
    }),
  ]);
}

function useTransfer(deviceId: string): TransferState {
  return useSyncExternalStore(
    subscribe,
    () => states.get(deviceId) ?? BLANK,
    () => BLANK,
  );
}

const DEFAULT_REMOTE = "/sdcard/Download";

/* -------------------------------------------------------------------------
 * The device-screen readout
 * ---------------------------------------------------------------------- */

/** "Pushing", "3/10", or nothing at rest. */
export function FilesSummary({ device, t }: { device: Device; t: TFunction }) {
  const state = useTransfer(device.id);
  if (!state.running) return null;
  if (state.progress?.total) {
    return (
      <span>
        {state.progress.done}/{state.progress.total}
      </span>
    );
  }
  return <span>{verbLabel(state.verb, t)}</span>;
}

function verbLabel(verb: Verb | null, t: TFunction): string {
  return verb === "push"
    ? t("inspectorApps.files.pushing")
    : verb === "pull"
      ? t("inspectorApps.files.pulling")
      : verb === "preview"
        ? t("inspectorApps.files.planning")
        : t("inspectorApps.files.syncing");
}

/* -------------------------------------------------------------------------
 * The section
 * ---------------------------------------------------------------------- */

export function FilesSection({ device }: { device: Device }) {
  const { t } = useTranslation();
  const state = useTransfer(device.id);

  const [local, setLocal] = useState("");
  const [remote, setRemote] = useState(DEFAULT_REMOTE);
  const [folder, setFolder] = useState(DEFAULT_REMOTE);
  const [removeExtra, setRemoveExtra] = useState(false);
  const [checksum, setChecksum] = useState(false);
  const [announcement, setAnnouncement] = useState<string | null>(null);

  const copy = useCallback(
    async (
      verb: "push" | "pull",
      localPath: string,
      remotePath: string,
      overwrite: boolean,
    ) => {
      const result = await invoke<TransferResult>(
        verb === "push" ? "push_file" : "pull_file",
        { id: device.id, localPath, remotePath, overwrite },
      );
      if (result.status === "exists") {
        patch(device.id, {
          running: false,
          conflict: { verb, path: result.path },
        });
        setAnnouncement(t("inspectorApps.files.exists", { path: result.path }));
        return;
      }
      if (result.status === "stopped") {
        patch(device.id, { running: false, stopped: true });
        setAnnouncement(t("inspectorApps.files.stopped"));
        return;
      }
      patch(device.id, { running: false, transfer: result });
      setAnnouncement(
        t(
          verb === "push"
            ? "inspectorApps.files.result.pushed"
            : "inspectorApps.files.result.pulled",
          {
            count: result.files,
            files: result.files,
            bytes: formatBytes(result.bytes ?? 0),
          },
        ),
      );
    },
    [device.id, t],
  );

  const run = useCallback(
    async (verb: Verb, overwrite = false) => {
      if (remote.trim().length === 0) return;
      let localPath = local.trim();
      let confirmed = overwrite;
      if (verb === "pull" && localPath.length === 0) {
        // No host path yet: ask where to save. The dialog asks its own
        // "replace?" question, so its answer counts as a yes.
        const chosen = await chooseSavePath(
          t("inspectorApps.files.pullTo"),
          leafOf(remote.trim()),
        );
        if (!chosen) return;
        localPath = chosen;
        confirmed = true;
        setLocal(chosen);
      }
      if (localPath.length === 0) return;
      await wire();
      patch(device.id, { ...BLANK, verb, running: true });
      try {
        if (verb === "push" || verb === "pull") {
          await copy(verb, localPath, remote.trim(), confirmed);
        } else {
          const report = await invoke<SyncReport>("sync_folder", {
            id: device.id,
            localDir: localPath,
            remoteDir: remote.trim(),
            options: {
              compare: checksum ? "checksum" : "size_and_time",
              delete_extraneous: removeExtra,
            },
            dryRun: verb === "preview",
          });
          patch(device.id, { running: false, sync: report });
          setAnnouncement(syncTitle(report, t));
        }
      } catch (error) {
        patch(device.id, { running: false, error: String(error) });
        setAnnouncement(String(error));
      }
    },
    [device.id, local, remote, checksum, removeExtra, copy, t],
  );

  const stop = useCallback(() => {
    void invoke<boolean>("stop_file_transfer", { id: device.id });
  }, [device.id]);

  const choose = useCallback(
    async (directory: boolean) => {
      const picked = await chooseHostPath(
        directory
          ? t("inspectorApps.files.chooseFolder")
          : t("inspectorApps.files.chooseFile"),
        directory,
      );
      if (picked) setLocal(picked);
    },
    [t],
  );

  const openFolder = useCallback((path: string) => {
    setFolder(path);
    setRemote(path);
  }, []);
  const pickFile = useCallback((path: string, parent: string) => {
    setFolder(parent);
    setRemote(path);
  }, []);

  const noRemote = remote.trim().length === 0;
  const noLocal = local.trim().length === 0;
  const progress = state.progress;
  const fraction = progress?.total
    ? progress.done / progress.total
    : state.bytes?.total
      ? Math.min(1, state.bytes.bytes / state.bytes.total)
      : null;

  return (
    <Body>
      <Announce message={announcement} />

      <div className="flex flex-col gap-2">
        <PathField
          label={t("inspectorApps.files.local")}
          value={local}
          placeholder={t("inspectorApps.files.localPlaceholder")}
          onChange={setLocal}
          disabled={state.running}
        />
        <Actions fill>
          <Pill
            size="md"
            className="h-11"
            disabled={state.running}
            onClick={() => void choose(false)}
          >
            {t("inspectorApps.files.chooseFile")}
          </Pill>
          <Pill
            size="md"
            className="h-11"
            disabled={state.running}
            onClick={() => void choose(true)}
          >
            {t("inspectorApps.files.chooseFolder")}
          </Pill>
        </Actions>
      </div>
      <PathField
        label={t("inspectorApps.files.remote")}
        hint={t("inspectorApps.files.remoteHint")}
        value={remote}
        placeholder={t("inspectorApps.files.remotePlaceholder")}
        onChange={setRemote}
        onSubmit={() => setFolder(remote.trim() || "/")}
        disabled={state.running}
      />

      <div className="flex flex-col gap-2">
        <Actions fill>
          <Pill
            tone="solid"
            size="md"
            className="h-11"
            disabled={noLocal || noRemote || state.running}
            onClick={() => void run("push")}
          >
            {t("inspectorApps.files.push")}
          </Pill>
          <Pill
            size="md"
            className="h-11"
            disabled={noRemote || state.running}
            onClick={() => void run("pull")}
          >
            {t("inspectorApps.files.pull")}
          </Pill>
        </Actions>
        <Actions fill>
          <Pill
            size="md"
            className="h-11"
            disabled={noLocal || noRemote || state.running}
            onClick={() => void run("preview")}
          >
            {t("inspectorApps.files.preview")}
          </Pill>
          <Pill
            size="md"
            className="h-11"
            disabled={noLocal || noRemote || state.running}
            onClick={() => void run("sync")}
          >
            {t("inspectorApps.files.sync")}
          </Pill>
        </Actions>
        {noRemote ? (
          <p className="text-muted px-1 text-xs">
            {t("inspectorApps.files.needPaths")}
          </p>
        ) : null}
      </div>

      {state.running ? (
        <div className="flex flex-col gap-2">
          <Waiting>{verbLabel(state.verb, t)}</Waiting>
          <Meter value={fraction} label={verbLabel(state.verb, t)} />
          {progress ? (
            <p
              className="font-data text-muted truncate text-xs"
              title={progress.rel}
            >
              {progress.done}/{progress.total} · {progress.rel}
            </p>
          ) : state.bytes ? (
            <p className="font-data text-muted text-xs">
              {state.bytes.total
                ? t("inspectorApps.files.bytesOf", {
                    done: formatBytes(state.bytes.bytes),
                    total: formatBytes(state.bytes.total),
                  })
                : formatBytes(state.bytes.bytes)}
            </p>
          ) : null}
          {state.running ? (
            <Actions fill>
              <Pill size="md" className="h-11" onClick={stop}>
                {t("inspectorApps.files.stop")}
              </Pill>
            </Actions>
          ) : null}
        </div>
      ) : null}

      {state.conflict ? (
        <div className="flex flex-col gap-3" role="alert">
          <p className="text-ink text-sm font-medium text-pretty break-all">
            {t("inspectorApps.files.exists", { path: state.conflict.path })}
          </p>
          <Actions fill>
            <Pill
              size="md"
              className="h-11"
              onClick={() => patch(device.id, { conflict: null })}
            >
              {t("inspectorApps.files.keep")}
            </Pill>
            <Pill
              tone="ghost"
              size="md"
              data-destructive=""
              className="h-11"
              onClick={() => {
                const verb = state.conflict?.verb;
                if (verb) void run(verb, true);
              }}
            >
              {t("inspectorApps.files.replace")}
            </Pill>
          </Actions>
        </div>
      ) : null}

      {state.stopped ? (
        <p className="text-muted text-sm">{t("inspectorApps.files.stopped")}</p>
      ) : null}

      {state.error ? (
        <Verdict
          ok={false}
          title={t("inspectorApps.state.failedTitle", {
            what: t("inspectorApps.files.what"),
          })}
          body={state.error}
          detailsLabel={t("inspectorApps.state.details")}
          hideLabel={t("inspectorApps.state.hideDetails")}
        />
      ) : null}

      {state.transfer ? (
        <TransferResult
          report={state.transfer}
          pull={state.verb === "pull"}
          t={t}
        />
      ) : null}

      {state.sync ? <SyncResult report={state.sync} t={t} /> : null}

      <Caption>{t("inspectorApps.files.syncTitle")}</Caption>
      <Rows>
        <SwitchRow
          label={t("inspectorApps.files.options.delete")}
          checked={removeExtra}
          onChange={setRemoveExtra}
          disabled={state.running}
        />
        <SwitchRow
          label={t("inspectorApps.files.options.checksum")}
          checked={checksum}
          onChange={setChecksum}
          disabled={state.running}
        />
      </Rows>

      <Browser
        device={device}
        folder={folder}
        remote={remote}
        onFolder={openFolder}
        onFile={pickFile}
        t={t}
      />
    </Body>
  );
}

/** The last part of a device path, as a default host file name. */
function leafOf(path: string): string {
  const parts = path.replace(/\/+$/, "").split("/");
  return parts[parts.length - 1] || "file";
}

/* -------------------------------------------------------------------------
 * The device's folders
 * ---------------------------------------------------------------------- */

const ENTRY_ROW = 48;

function join(folder: string, name: string): string {
  return folder === "/" ? `/${name}` : `${folder}/${name}`;
}

function parentOf(path: string): string {
  const trimmed = path.replace(/\/+$/, "");
  const at = trimmed.lastIndexOf("/");
  return at <= 0 ? "/" : trimmed.slice(0, at);
}

type ListingState =
  | { state: "loading"; listing: Listing | null }
  | { state: "ready"; listing: Listing }
  | { state: "error"; listing: null; error: string };

/**
 * One device path through `list_guest_folder`. A file path answers as that
 * file in its folder, so Enter on a file path opens the folder and selects
 * the file.
 */
function useListing(deviceId: string, folder: string) {
  const [listing, setListing] = useState<ListingState>({
    state: "loading",
    listing: null,
  });
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let alive = true;
    void attempt;
    setListing((previous) => ({ state: "loading", listing: previous.listing }));
    invoke<Listing>("list_guest_folder", { id: deviceId, path: folder })
      .then((next) => {
        if (alive) setListing({ state: "ready", listing: next });
      })
      .catch((error: unknown) => {
        if (alive)
          setListing({ state: "error", listing: null, error: String(error) });
      });
    return () => {
      alive = false;
    };
  }, [deviceId, folder, attempt]);

  const retry = useCallback(() => setAttempt((value) => value + 1), []);
  return { listing, retry };
}

function Browser({
  device,
  folder,
  remote,
  onFolder,
  onFile,
  t,
}: {
  device: Device;
  folder: string;
  remote: string;
  onFolder: (path: string) => void;
  onFile: (path: string, folder: string) => void;
  t: TFunction;
}) {
  const { listing, retry } = useListing(device.id, folder);
  const current = listing.listing;

  // A typed file path lists as a file: open its folder and select it.
  useEffect(() => {
    if (current?.kind === "file") onFile(current.path, current.folder);
  }, [current, onFile]);

  const shownFolder = current?.kind === "folder" ? current.path : folder;
  const entries = current?.kind === "folder" ? current.entries : [];
  const up = shownFolder !== "/";
  const rows = entries.length + (up ? 1 : 0);
  const height = Math.min(ENTRY_ROW * 6, Math.max(ENTRY_ROW, rows * ENTRY_ROW));
  const count = useAnimatedNumber(entries.length);
  const failure =
    listing.state === "error"
      ? listing.error
      : current?.kind === "unreadable"
        ? current.reason
        : null;

  return (
    <>
      <Caption aside={current?.kind === "folder" ? count : undefined}>
        {t("inspectorApps.files.browse")}
      </Caption>

      <div className="-mt-2 flex items-center gap-1">
        <p
          className="font-data text-muted min-w-0 flex-1 truncate text-sm"
          title={shownFolder}
        >
          {shownFolder}
        </p>
        <RoundButton
          label={t("inspectorApps.files.reread")}
          onClick={retry}
          disabled={listing.state === "loading"}
          className="size-11 shrink-0"
        >
          <Icon name="restart" className="size-5" />
        </RoundButton>
      </div>

      {listing.state === "loading" && !current ? (
        <Waiting>{t("inspectorApps.files.listing")}</Waiting>
      ) : null}
      {failure !== null ? (
        <ReadState
          state="error"
          error={failure}
          onRetry={retry}
          retryLabel={t("inspectorApps.state.retry")}
          loadingLabel={t("inspectorApps.files.listing")}
          failedLabel={t("inspectorApps.files.listFailed")}
        />
      ) : null}
      {current?.kind === "folder" && entries.length === 0 ? (
        <p className="text-muted text-sm text-pretty">
          {t("inspectorApps.files.folderEmpty")}
        </p>
      ) : null}
      {current?.kind === "folder" && current.truncated ? (
        <p className="text-muted text-xs text-pretty">
          {t("inspectorApps.files.truncated", { count: entries.length })}
        </p>
      ) : null}

      {current?.kind === "folder" && rows > 0 ? (
        <Rows>
          <VirtualList
            ariaLabel={t("inspectorApps.files.browse")}
            count={rows}
            rowHeight={ENTRY_ROW}
            height={height}
            renderRow={(index) => {
              if (up && index === 0) {
                return (
                  <UpRow
                    key=".."
                    label={t("inspectorApps.files.up")}
                    onPress={() => onFolder(parentOf(shownFolder))}
                  />
                );
              }
              const entry = entries[up ? index - 1 : index];
              if (!entry) return null;
              const path = join(shownFolder, entry.name);
              return (
                <EntryRow
                  key={path}
                  entry={entry}
                  picked={!entry.folder && remote.trim() === path}
                  label={
                    entry.folder
                      ? t("inspectorApps.files.openFolder", {
                          name: entry.name,
                        })
                      : t("inspectorApps.files.useFile", { name: entry.name })
                  }
                  onPress={() =>
                    entry.folder ? onFolder(path) : onFile(path, shownFolder)
                  }
                />
              );
            }}
          />
        </Rows>
      ) : null}
    </>
  );
}

function UpRow({ label, onPress }: { label: string; onPress: () => void }) {
  return (
    <button
      type="button"
      data-pressable
      onClick={onPress}
      className="group-row text-muted flex w-full items-center gap-3 px-4 text-left"
      style={{ height: ENTRY_ROW }}
    >
      <Icon name="back" className="size-5 shrink-0" />
      <span className="min-w-0 flex-1 truncate text-sm">{label}</span>
    </button>
  );
}

function EntryRow({
  entry,
  picked,
  label,
  onPress,
}: {
  entry: FolderEntry;
  picked: boolean;
  label: string;
  onPress: () => void;
}) {
  return (
    <button
      type="button"
      data-pressable
      onClick={onPress}
      title={label}
      aria-label={label}
      aria-pressed={entry.folder ? undefined : picked}
      className="group-row flex w-full items-center gap-3 px-4 text-left"
      style={{ height: ENTRY_ROW }}
    >
      <EntryGlyph folder={entry.folder} />
      <span
        className={cn(
          "font-data min-w-0 flex-1 truncate text-sm",
          picked ? "text-ink font-medium" : "text-ink",
        )}
      >
        {entry.name}
      </span>
      {picked ? (
        <Icon name="check" className="text-ink size-5 shrink-0" />
      ) : entry.folder ? (
        <svg
          viewBox="0 0 20 20"
          className="text-faint size-4 shrink-0"
          fill="none"
          stroke="currentColor"
          strokeWidth={1.8}
          strokeLinecap="round"
          strokeLinejoin="round"
          aria-hidden="true"
        >
          <path d="m7.5 4.5 5.5 5.5-5.5 5.5" />
        </svg>
      ) : null}
    </button>
  );
}

/** A folder or a page, in the 1.5px line of the icon set. */
function EntryGlyph({ folder }: { folder: boolean }) {
  return (
    <svg
      viewBox="0 0 20 20"
      className="text-muted size-5 shrink-0"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {folder ? (
        <path d="M2.75 5.5a1.5 1.5 0 0 1 1.5-1.5h3.5l2 2h6a1.5 1.5 0 0 1 1.5 1.5v7a1.5 1.5 0 0 1-1.5 1.5h-11.5a1.5 1.5 0 0 1-1.5-1.5Z" />
      ) : (
        <>
          <path d="M5 2.75h6.5l3.5 3.5v11h-10Z" />
          <path d="M11.5 2.75v3.5H15" />
        </>
      )}
    </svg>
  );
}

/* -------------------------------------------------------------------------
 * Results
 * ---------------------------------------------------------------------- */

function TransferResult({
  report,
  pull,
  t,
}: {
  report: TransferReport;
  pull: boolean;
  t: TFunction;
}) {
  const files = useAnimatedNumber(report.files);
  return (
    <div className="sec-arrive flex flex-col gap-1">
      <Verdict
        ok
        title={t(
          pull
            ? "inspectorApps.files.result.pulled"
            : "inspectorApps.files.result.pushed",
          {
            count: report.files,
            files,
            bytes: formatBytes(report.bytes ?? 0),
          },
        )}
        body={
          report.elapsed
            ? t("inspectorApps.files.result.elapsed", { time: report.elapsed })
            : null
        }
        raw={report.detail}
        detailsLabel={t("inspectorApps.state.details")}
        hideLabel={t("inspectorApps.state.hideDetails")}
      />
      {report.storage_note ? (
        <p className="text-muted text-xs text-pretty">{report.storage_note}</p>
      ) : null}
    </div>
  );
}

/** The one line that says what a sync did. */
function syncTitle(report: SyncReport, t: TFunction): string {
  const counts = {
    files: report.pushed,
    total: report.plan.upload.length,
    bytes: formatBytes(report.bytes_pushed),
  };
  if (report.stopped) {
    return report.pushed === 0
      ? t("inspectorApps.files.result.stoppedEarly")
      : t("inspectorApps.files.result.syncStopped", counts);
  }
  if (report.plan.upload.length === 0 && report.plan.remove.length === 0) {
    return t("inspectorApps.files.result.nothingToDo");
  }
  if (report.dry_run) {
    return t("inspectorApps.files.result.planOnly", {
      count: report.plan.upload.length,
      files: report.plan.upload.length,
      bytes: formatBytes(report.plan.upload_bytes),
    });
  }
  return t("inspectorApps.files.result.synced", counts);
}

function SyncResult({ report, t }: { report: SyncReport; t: TFunction }) {
  return (
    <div className="sec-arrive flex flex-col gap-1">
      <Verdict
        ok={report.failures.length === 0}
        title={syncTitle(report, t)}
        body={[
          report.plan.skip.length > 0
            ? t("inspectorApps.files.result.skipped", {
                count: report.plan.skip.length,
              })
            : null,
          report.removed > 0
            ? t("inspectorApps.files.result.removed", { count: report.removed })
            : null,
          report.failures.length > 0
            ? t("inspectorApps.files.result.failures", {
                count: report.failures.length,
              })
            : null,
        ]
          .filter(Boolean)
          .join(" · ")}
        raw={
          report.failures.length > 0
            ? report.failures
                .map((failure) => `${failure.rel}: ${failure.reason}`)
                .join("\n")
            : null
        }
        detailsLabel={t("inspectorApps.state.details")}
        hideLabel={t("inspectorApps.state.hideDetails")}
      />
      {report.storage_note ? (
        <p className="text-muted text-xs text-pretty">{report.storage_note}</p>
      ) : null}
    </div>
  );
}
