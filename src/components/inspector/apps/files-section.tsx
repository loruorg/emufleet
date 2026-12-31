"use client";

/**
 * The files of an emulator: walk through its folders, copy files into the one
 * that is open, save a file from it.
 *
 * Nothing is replaced without a yes: the backend answers `exists`, and the
 * section asks once for all files. A path from the save dialog is confirmed
 * there.
 *
 * The run state is a module store keyed by device, not component state: a
 * large copy takes minutes, and the screen it was started from can be left at
 * once.
 */

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import type { TFunction } from "i18next";
import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";

import { Download, Icon, Plus } from "@/components/icons";
import { chooseSavePath } from "@/components/inspector/apps/dialogs";
import {
  Announce,
  ReadState,
  Verdict,
} from "@/components/inspector/apps/parts";
import { VirtualList } from "@/components/inspector/apps/virtual-list";
import {
  Actions,
  Body,
  Meter,
  Rows,
  TextInput,
} from "@/components/inspector/kit";
import { Pill, RoundButton } from "@/components/phone/screen";
import { Waiting } from "@/components/ui/states";
import { messageOf } from "@/hooks/use-fleet";
import {
  type FolderEntry,
  type Listing,
  TRANSFER_PROGRESS_EVENT,
  type TransferProgress,
  type TransferResult,
} from "@/types/apps";
import type { Device } from "@/types/device";

/** Files on their way into a folder of the emulator, or out of it. */
type Copy =
  | { way: "in"; files: string[]; folder: string }
  | { way: "out"; from: string; to: string };

interface CopyState {
  /** The copy that runs, or that ran last. */
  copy: Copy | null;
  running: boolean;
  done: number;
  bytes: TransferProgress | null;
  /** Files that are there already, waiting for a yes. */
  exist: string[];
  result: string | null;
  error: string | null;
}

const BLANK: CopyState = {
  copy: null,
  running: false,
  done: 0,
  bytes: null,
  exist: [],
  result: null,
  error: null,
};

const states = new Map<string, CopyState>();
const listeners = new Set<() => void>();
let wired = false;

function patch(deviceId: string, next: Partial<CopyState>) {
  states.set(deviceId, { ...(states.get(deviceId) ?? BLANK), ...next });
  for (const listener of listeners) listener();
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
  await listen<TransferProgress>(TRANSFER_PROGRESS_EVENT, (event) => {
    if (states.get(event.payload.device_id)?.running) {
      patch(event.payload.device_id, { bytes: event.payload });
    }
  });
}

function useCopy(deviceId: string): CopyState {
  return useSyncExternalStore(
    subscribe,
    () => states.get(deviceId) ?? BLANK,
    () => BLANK,
  );
}

/** Run a copy, and say what happened. */
async function runCopy(
  deviceId: string,
  copy: Copy,
  replace: boolean,
  t: TFunction,
): Promise<void> {
  if (states.get(deviceId)?.running) return;
  await wire();
  patch(deviceId, { ...BLANK, copy, running: true });
  const files = copy.way === "in" ? copy.files : [copy.from];
  const exist: string[] = [];
  let copied = 0;
  try {
    for (const [index, file] of files.entries()) {
      patch(deviceId, { done: index, bytes: null });
      const result = await invoke<TransferResult>(
        copy.way === "in" ? "push_file" : "pull_file",
        copy.way === "in"
          ? {
              id: deviceId,
              localPath: file,
              remotePath: copy.folder,
              overwrite: replace,
            }
          : {
              id: deviceId,
              localPath: copy.to,
              remotePath: file,
              overwrite: replace,
            },
      );
      if (result.status === "stopped") {
        patch(deviceId, {
          running: false,
          result: t("inspectorApps.files.stopped"),
        });
        return;
      }
      if (result.status === "exists") exist.push(file);
      else copied += 1;
    }
    patch(deviceId, {
      running: false,
      exist,
      result:
        copied === 0
          ? null
          : copy.way === "in"
            ? t("inspectorApps.files.added", { count: copied })
            : t("inspectorApps.files.saved", { name: leafOf(copy.from) }),
    });
  } catch (failure) {
    patch(deviceId, { running: false, error: messageOf(failure) });
  }
}

const START = "/sdcard";

/** How many files of how many, while a copy runs. */
export function FilesSummary({ device, t }: { device: Device; t: TFunction }) {
  const state = useCopy(device.id);
  if (!state.running) return null;
  return <span>{t("inspectorApps.files.copying")}</span>;
}

/* -------------------------------------------------------------------------
 * The section
 * ---------------------------------------------------------------------- */

export function FilesSection({ device }: { device: Device }) {
  const { t } = useTranslation();
  const state = useCopy(device.id);
  const [folder, setFolder] = useState(START);
  const { listing, retry } = useListing(device.id, folder);
  const { running } = state;

  // A finished copy can have a new file in the open folder.
  useEffect(() => {
    if (!running) retry();
  }, [running, retry]);

  const current = listing.listing;
  const shown = current?.kind === "folder" ? current.path : folder;

  const add = async () => {
    const picked = await open({
      title: t("inspectorApps.files.addTitle"),
      multiple: true,
      directory: false,
    });
    const files = Array.isArray(picked) ? picked : picked ? [picked] : [];
    if (files.length === 0) return;
    await runCopy(device.id, { way: "in", files, folder: shown }, false, t);
  };

  const save = useCallback(
    async (path: string) => {
      const to = await chooseSavePath(
        t("inspectorApps.files.saveTitle", { name: leafOf(path) }),
        leafOf(path),
      );
      if (to) {
        await runCopy(device.id, { way: "out", from: path, to }, true, t);
      }
    },
    [device.id, t],
  );

  return (
    <Body>
      <Announce message={state.error ?? state.result} />

      <Actions fill>
        <Pill
          tone="solid"
          className="h-11"
          disabled={running || current?.kind !== "folder"}
          onClick={() => void add()}
        >
          <Plus className="size-4" />
          {t("inspectorApps.files.add")}
        </Pill>
      </Actions>

      <CopyReport device={device} state={state} t={t} />

      <Browser
        listing={listing}
        folder={shown}
        busy={running}
        onFolder={setFolder}
        onSave={(path) => void save(path)}
        onRetry={retry}
        t={t}
      />
    </Body>
  );
}

/** The last part of a path on either side. */
function leafOf(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;
}

function CopyReport({
  device,
  state,
  t,
}: {
  device: Device;
  state: CopyState;
  t: TFunction;
}) {
  const { copy, bytes, exist } = state;
  if (state.running && copy) {
    const total = copy.way === "in" ? copy.files.length : 1;
    const share = bytes?.total ? Math.min(1, bytes.bytes / bytes.total) : 0;
    const label =
      total > 1
        ? t("inspectorApps.files.copyingOf", { done: state.done + 1, total })
        : t("inspectorApps.files.copying");
    return (
      <div className="flex flex-col gap-2">
        <Waiting>{label}</Waiting>
        <Meter
          value={
            total > 1 || bytes?.total ? (state.done + share) / total : null
          }
          label={label}
        />
        <Actions fill>
          <Pill
            className="h-11"
            onClick={() =>
              void invoke<boolean>("stop_file_transfer", { id: device.id })
            }
          >
            {t("inspectorApps.files.stop")}
          </Pill>
        </Actions>
      </div>
    );
  }
  return (
    <>
      {state.error ? (
        <Verdict
          ok={false}
          title={t("inspectorApps.files.failed")}
          body={state.error}
          detailsLabel={t("inspectorApps.state.details")}
          hideLabel={t("inspectorApps.state.hideDetails")}
        />
      ) : null}
      {state.result ? (
        <p className="text-muted px-1 text-sm">{state.result}</p>
      ) : null}
      {copy?.way === "in" && exist.length > 0 ? (
        <div className="flex flex-col gap-3" role="alert">
          <p className="text-ink text-sm font-medium break-words">
            {t("inspectorApps.files.exists", {
              count: exist.length,
              name: leafOf(exist[0]),
            })}
          </p>
          <Actions fill>
            <Pill
              className="h-11"
              onClick={() => patch(device.id, { exist: [] })}
            >
              {t("inspectorApps.files.keep")}
            </Pill>
            <Pill
              tone="ghost"
              data-destructive=""
              className="h-11"
              onClick={() =>
                void runCopy(device.id, { ...copy, files: exist }, true, t)
              }
            >
              {t("inspectorApps.files.replace")}
            </Pill>
          </Actions>
        </div>
      ) : null}
    </>
  );
}

/* -------------------------------------------------------------------------
 * The emulator's folders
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
  listing,
  folder,
  busy,
  onFolder,
  onSave,
  onRetry,
  t,
}: {
  listing: ListingState;
  folder: string;
  busy: boolean;
  onFolder: (path: string) => void;
  onSave: (path: string) => void;
  onRetry: () => void;
  t: TFunction;
}) {
  const current = listing.listing;
  const [typed, setTyped] = useState(folder);
  useEffect(() => setTyped(folder), [folder]);

  // A typed path of a file opens the folder that it is in.
  useEffect(() => {
    if (current?.kind === "file") onFolder(current.folder);
  }, [current, onFolder]);

  const entries = current?.kind === "folder" ? current.entries : [];
  const up = folder !== "/";
  const rows = entries.length + (up ? 1 : 0);
  const height = Math.min(ENTRY_ROW * 8, Math.max(ENTRY_ROW, rows * ENTRY_ROW));
  const failure =
    listing.state === "error"
      ? listing.error
      : current?.kind === "unreadable"
        ? current.reason
        : null;

  return (
    <>
      <div className="flex items-center gap-1">
        <TextInput
          data
          aria-label={t("inspectorApps.files.path")}
          value={typed}
          spellCheck={false}
          autoComplete="off"
          autoCapitalize="off"
          title={typed}
          onChange={(event) => setTyped(event.target.value)}
          onKeyDown={(event) => {
            if (event.key !== "Enter") return;
            event.preventDefault();
            onFolder(typed.trim() || "/");
          }}
          className="min-w-0 flex-1"
        />
        <RoundButton
          label={t("inspectorApps.files.reread")}
          onClick={onRetry}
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
          onRetry={onRetry}
          retryLabel={t("inspectorApps.state.retry")}
          loadingLabel={t("inspectorApps.files.listing")}
          failedLabel={t("inspectorApps.files.listFailed")}
        />
      ) : null}
      {current?.kind === "folder" && current.truncated ? (
        <p className="text-muted text-xs text-pretty">
          {t("inspectorApps.files.truncated", { count: entries.length })}
        </p>
      ) : null}

      {current?.kind === "folder" && rows > 0 ? (
        <Rows>
          <VirtualList
            ariaLabel={folder}
            count={rows}
            rowHeight={ENTRY_ROW}
            height={height}
            renderRow={(index) => {
              if (up && index === 0) {
                return (
                  <UpRow
                    key=".."
                    label={t("inspectorApps.files.up")}
                    onPress={() => onFolder(parentOf(folder))}
                  />
                );
              }
              const entry = entries[up ? index - 1 : index];
              if (!entry) return null;
              const path = join(folder, entry.name);
              return (
                <EntryRow
                  key={path}
                  entry={entry}
                  disabled={busy && !entry.folder}
                  label={t(
                    entry.folder
                      ? "inspectorApps.files.openFolder"
                      : "inspectorApps.files.save",
                    { name: entry.name },
                  )}
                  onPress={() => (entry.folder ? onFolder(path) : onSave(path))}
                />
              );
            }}
          />
        </Rows>
      ) : null}
      {current?.kind === "folder" && entries.length === 0 ? (
        <p className="text-muted px-1 text-sm text-pretty">
          {t("inspectorApps.files.folderEmpty")}
        </p>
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
  label,
  disabled,
  onPress,
}: {
  entry: FolderEntry;
  label: string;
  disabled: boolean;
  onPress: () => void;
}) {
  return (
    <button
      type="button"
      data-pressable
      onClick={onPress}
      title={label}
      aria-label={label}
      disabled={disabled}
      className="group-row flex w-full items-center gap-3 px-4 text-left disabled:opacity-(--disabled)"
      style={{ height: ENTRY_ROW }}
    >
      <EntryGlyph folder={entry.folder} />
      <span className="font-data text-ink min-w-0 flex-1 truncate text-sm">
        {entry.name}
      </span>
      {entry.folder ? (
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
      ) : (
        <Download className="text-faint size-4 shrink-0" />
      )}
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
