"use client";

import { invoke } from "@tauri-apps/api/core";
import { useEffect, useSyncExternalStore } from "react";

import { abiForArch } from "@/components/images/catalogue-model";
import { watchDownloads } from "@/hooks/download-store";
import { invokeList } from "@/lib/ipc";
import type {
  HostSupport,
  ImageListing,
  LicenseStatus,
  SystemImage,
  ToolStatus,
} from "@/types/sdk";

/**
 * The shared image reads: the catalogue, the installed images, the tools, the
 * download cache, the licence ledger and the host's native ABI.
 *
 * The library and Create both read images from here, so there is one cache.
 * Each read lives once at module scope, runs one request at a time, and is
 * shared by every screen that asks for it. Every install that ends, whoever
 * started it (this window, setup or an agent), rereads them.
 */

export type LoadState = "loading" | "ready" | "error";

function createStore<T extends object>(initial: T) {
  let value = initial;
  const listeners = new Set<() => void>();
  return {
    get: () => value,
    set(patch: Partial<T>) {
      value = { ...value, ...patch };
      for (const listener of listeners) listener();
    },
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}

/* -------------------------------------------------------------------------
 * The catalogue
 * ---------------------------------------------------------------------- */

export interface Catalogue {
  sdkPath: string | null;
  images: SystemImage[];
  state: LoadState;
  /** The last read's failure. Over a good list, the list is kept. */
  error: string | null;
  /** A partial-manifest warning: the list is usable but incomplete. */
  warning: string | null;
  /** No manifest was readable: the list holds only what is on disk. */
  unreachable: boolean;
  /** A reread is running over a list that is already shown. */
  refreshing: boolean;
}

const LOADING: Catalogue = {
  sdkPath: null,
  images: [],
  state: "loading",
  error: null,
  warning: null,
  unreachable: false,
  refreshing: false,
};

const catalogue = createStore<Catalogue>(LOADING);
let catalogueRun: Promise<void> | null = null;
let catalogueSerial = 0;
let catalogueAgain = false;

function loadCatalogue(sdkPath: string): Promise<void> {
  const current = catalogue.get();
  if (catalogueRun && current.sdkPath === sdkPath) {
    // A reread asked for mid-read runs once more afterwards, so an install
    // that finished during the read is never missed.
    catalogueAgain = true;
    return catalogueRun;
  }
  const warm = current.sdkPath === sdkPath && current.state === "ready";
  catalogue.set(warm ? { refreshing: true } : { ...LOADING, sdkPath });
  const serial = ++catalogueSerial;
  const run = (async () => {
    try {
      const listing = await invoke<ImageListing | null>(
        "list_images_detailed_cmd",
        { sdkPath },
      );
      if (serial !== catalogueSerial) return;
      catalogue.set({
        images: Array.isArray(listing?.images) ? listing.images : [],
        unreachable: Boolean(listing?.repository_unreachable),
        warning: listing?.warning ?? null,
        state: "ready",
        error: null,
      });
    } catch (err) {
      if (serial !== catalogueSerial) return;
      catalogue.set(
        warm ? { error: String(err) } : { state: "error", error: String(err) },
      );
    } finally {
      if (serial === catalogueSerial) {
        catalogue.set({ refreshing: false });
        catalogueRun = null;
        if (catalogueAgain) {
          catalogueAgain = false;
          void loadCatalogue(sdkPath);
        }
      }
    }
  })();
  catalogueRun = run;
  return run;
}

/** Reread the catalogue for the SDK it was last read from. */
export function reloadCatalogue(): Promise<void> {
  const { sdkPath } = catalogue.get();
  return sdkPath ? loadCatalogue(sdkPath) : Promise.resolve();
}

/** The catalogue for an SDK, read on first use and shared after that. */
export function useCatalogue(sdkPath: string | null): Catalogue {
  watchInstalls();
  const snapshot = useSyncExternalStore(
    catalogue.subscribe,
    catalogue.get,
    catalogue.get,
  );
  useEffect(() => {
    if (!sdkPath || catalogue.get().sdkPath === sdkPath) return;
    void loadCatalogue(sdkPath);
  }, [sdkPath]);
  return snapshot.sdkPath === sdkPath ? snapshot : LOADING;
}

/* -------------------------------------------------------------------------
 * Small reads: installed images, tools, the download cache
 * ---------------------------------------------------------------------- */

export interface Read<T> {
  sdkPath: string | null;
  data: T | null;
  state: LoadState;
  error: string | null;
}

/**
 * One shared read per SDK path. A reread asked for while one runs runs once
 * more afterwards, so an install that ended during the read is never missed.
 */
function createRead<T>(load: (sdkPath: string) => Promise<T>) {
  const empty: Read<T> = {
    sdkPath: null,
    data: null,
    state: "loading",
    error: null,
  };
  const store = createStore<Read<T>>(empty);
  let running: Promise<void> | null = null;
  let again = false;
  const run = (sdkPath: string): Promise<void> => {
    if (running && store.get().sdkPath === sdkPath) {
      again = true;
      return running;
    }
    if (store.get().sdkPath !== sdkPath) store.set({ ...empty, sdkPath });
    running = load(sdkPath)
      .then((data) => store.set({ data, state: "ready", error: null }))
      .catch((err: unknown) =>
        store.set({ state: "error", error: String(err) }),
      )
      .finally(() => {
        running = null;
        if (again) {
          again = false;
          void run(sdkPath);
        }
      });
    return running;
  };
  return {
    store,
    empty,
    run,
    reload(): Promise<void> {
      const { sdkPath } = store.get();
      return sdkPath ? run(sdkPath) : Promise.resolve();
    },
  };
}

type SharedRead<T> = ReturnType<typeof createRead<T>>;

/** A shared read for an SDK, started on first use. */
export function useRead<T>(
  read: SharedRead<T>,
  sdkPath: string | null,
): Read<T> {
  watchInstalls();
  const snapshot = useSyncExternalStore(
    read.store.subscribe,
    read.store.get,
    read.store.get,
  );
  useEffect(() => {
    if (!sdkPath || read.store.get().sdkPath === sdkPath) return;
    void read.run(sdkPath);
  }, [read, sdkPath]);
  return snapshot.sdkPath === sdkPath ? snapshot : read.empty;
}

/** Installed images, read from disk only: fast, and offline. */
export const installedImages = createRead((sdkPath) =>
  invokeList<SystemImage>("list_installed_images_cmd", { sdkPath }),
);

/** The emulator and the platform tools, with their update state. */
export const tools = createRead((sdkPath) =>
  invokeList<ToolStatus>("list_tools_cmd", { sdkPath }),
);

/** Bytes the download cache holds that no running install uses. */
export const downloadCache = createRead(() =>
  invoke<number>("download_cache_size_cmd"),
);

/** Empty the download cache. Returns the bytes freed. */
export async function clearDownloadCache(): Promise<number> {
  const freed = await invoke<number>("clear_download_cache_cmd");
  await downloadCache.reload();
  return freed;
}

/** Reread every image list, after an install, an uninstall or setup. */
export function reloadImages(): Promise<void> {
  return Promise.all([
    reloadCatalogue(),
    installedImages.reload(),
    tools.reload(),
    downloadCache.reload(),
  ]).then(() => undefined);
}

let watching = false;

/** Reread when any install ends: from this window, setup or an agent. */
function watchInstalls() {
  if (watching) return;
  watching = true;
  watchDownloads((kind) => {
    if (kind !== "started") void reloadImages();
  });
}

/* -------------------------------------------------------------------------
 * The licence ledger
 * ---------------------------------------------------------------------- */

export interface Ledger {
  sdkPath: string | null;
  licences: LicenseStatus[];
  state: LoadState;
  error: string | null;
  /** The licence id being written, so its control can say so. */
  writing: string | null;
  /** A failed accept or withdraw, kept beside the control that failed. */
  writeError: string | null;
}

const LEDGER_LOADING: Ledger = {
  sdkPath: null,
  licences: [],
  state: "loading",
  error: null,
  writing: null,
  writeError: null,
};

const ledger = createStore<Ledger>(LEDGER_LOADING);
let ledgerSerial = 0;

async function loadLedger(sdkPath: string): Promise<void> {
  const serial = ++ledgerSerial;
  ledger.set({ ...LEDGER_LOADING, sdkPath });
  try {
    const licences = await invokeList<LicenseStatus>("list_sdk_licenses_cmd", {
      sdkPath,
    });
    if (serial === ledgerSerial) ledger.set({ licences, state: "ready" });
  } catch (err) {
    if (serial === ledgerSerial)
      ledger.set({ state: "error", error: String(err) });
  }
}

export function reloadLedger(): Promise<void> {
  const { sdkPath } = ledger.get();
  return sdkPath ? loadLedger(sdkPath) : Promise.resolve();
}

function markLicence(id: string, accepted: boolean) {
  ledger.set({
    licences: ledger
      .get()
      .licences.map((row) => (row.id === id ? { ...row, accepted } : row)),
  });
}

/**
 * Record acceptance. The hash is taken over exactly these bytes, so the text
 * goes back verbatim, never a trimmed or re-wrapped copy.
 */
export async function acceptLicence(licence: LicenseStatus): Promise<void> {
  const { sdkPath } = ledger.get();
  if (!sdkPath) return;
  ledger.set({ writing: licence.id, writeError: null });
  try {
    await invoke<string>("accept_sdk_license_cmd", {
      sdkPath,
      id: licence.id,
      licenseType: licence.license_type,
      text: licence.text,
    });
    markLicence(licence.id, true);
  } catch (err) {
    ledger.set({ writeError: String(err) });
  } finally {
    ledger.set({ writing: null });
  }
}

export async function revokeLicence(licence: LicenseStatus): Promise<void> {
  const { sdkPath } = ledger.get();
  if (!sdkPath) return;
  ledger.set({ writing: licence.id, writeError: null });
  try {
    await invoke("revoke_sdk_license_cmd", { sdkPath, id: licence.id });
    markLicence(licence.id, false);
  } catch (err) {
    ledger.set({ writeError: String(err) });
  } finally {
    ledger.set({ writing: null });
  }
}

export function useLedger(sdkPath: string | null): Ledger {
  const snapshot = useSyncExternalStore(
    ledger.subscribe,
    ledger.get,
    ledger.get,
  );
  useEffect(() => {
    if (!sdkPath || ledger.get().sdkPath === sdkPath) return;
    void loadLedger(sdkPath);
  }, [sdkPath]);
  return snapshot.sdkPath === sdkPath ? snapshot : LEDGER_LOADING;
}

/* -------------------------------------------------------------------------
 * The host's native ABI
 * ---------------------------------------------------------------------- */

const host = createStore<{ abi: string | null; read: boolean }>({
  abi: null,
  read: false,
});

/**
 * The ABI this host runs without translation, from the offline host check.
 * `null` until it is known, and when the backend cannot say.
 */
export function useHostAbi(): string | null {
  const snapshot = useSyncExternalStore(host.subscribe, host.get, host.get);
  useEffect(() => {
    if (host.get().read) return;
    host.set({ read: true });
    invoke<HostSupport | null>("sdk_host_support_offline_cmd")
      .then((support) => host.set({ abi: abiForArch(support?.host_arch) }))
      .catch(() => {
        // Without an answer nothing is recommended; every variant stays listed.
      });
  }, []);
  return snapshot.abi;
}
