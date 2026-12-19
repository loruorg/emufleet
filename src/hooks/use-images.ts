"use client";

/**
 * The SDK catalogue, the install queue and the licence ledger.
 *
 * Two failures of the surface this replaces are designed out here rather than
 * patched over in the view:
 *
 * 1. **Installs are a SET, never a slot.** The old manager kept one
 *    `busyPackage` string, so starting a second install silently overwrote the
 *    first one's state and left a row stuck on "Installing…" forever. Every job
 *    here is keyed by package id, so ten concurrent downloads each keep their
 *    own bytes, rate and phase.
 * 2. **Loading is a state, not an absence.** The old hook dropped its `loading`
 *    flag on the floor, so a cold start rendered "no images" — a lie. Every
 *    fetch here reports `loading | ready | error`, and an unreachable
 *    repository is distinguished from an empty one.
 */

import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";

import {
  cancelAllDownloads,
  cancelDownload,
  type DownloadEvent,
  dismissDownload,
  type InstallJob,
  startDownload,
  useDownloads,
  watchDownloads,
} from "@/hooks/download-store";
import { invokeList } from "@/lib/ipc";
import type {
  ImageDependent,
  ImageListing,
  LicenseStatus,
  SystemImage,
} from "@/types/sdk";

/* -------------------------------------------------------------------------
 * Shared load state
 * ---------------------------------------------------------------------- */

/** Every remote read in this surface reports one of these. */
export type LoadState = "loading" | "ready" | "error";

/* -------------------------------------------------------------------------
 * The catalogue
 * ---------------------------------------------------------------------- */

export interface CatalogueResult {
  images: SystemImage[];
  state: LoadState;
  /** Set only in the `error` state. Names what failed, verbatim. */
  error: string | null;
  /** A partial-manifest warning. The list is usable but incomplete. */
  warning: string | null;
  /** True when no manifest was readable: the list is local-only, not empty. */
  repositoryUnreachable: boolean;
  /** A refresh that is running over an already-populated list. */
  refreshing: boolean;
  refresh: () => Promise<void>;
}

export function useImageCatalogue(sdkPath: string | null): CatalogueResult {
  const [images, setImages] = useState<SystemImage[]>([]);
  const [state, setState] = useState<LoadState>("loading");
  const [error, setError] = useState<string | null>(null);
  const [warning, setWarning] = useState<string | null>(null);
  const [unreachable, setUnreachable] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const loaded = useRef(false);

  const refresh = useCallback(async () => {
    if (!sdkPath) {
      // No usable SDK is not an error and not an empty catalogue: there is
      // simply nothing to ask yet. The bootstrap surface owns this case.
      setImages([]);
      setState("ready");
      return;
    }
    if (loaded.current) setRefreshing(true);
    else setState("loading");
    setError(null);
    try {
      const listing = await invoke<ImageListing>("list_images_detailed_cmd", {
        sdkPath,
      });
      setImages(listing.images);
      setUnreachable(listing.repository_unreachable);
      setWarning(listing.warning);
      setState("ready");
      loaded.current = true;
    } catch (err) {
      // Never swallowed into console.error: a production build strips that and
      // the surface would render a false empty state.
      setError(String(err));
      setState("error");
    } finally {
      setRefreshing(false);
    }
  }, [sdkPath]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  return {
    images,
    state,
    error,
    warning,
    repositoryUnreachable: unreachable,
    refreshing,
    refresh,
  };
}

/* -------------------------------------------------------------------------
 * The install queue
 *
 * The queue itself is NOT here. It lives at module scope in
 * `@/hooks/download-store`, because a 1.6 GB transfer outlives the pane that
 * started it and two copies of it disagreed. What remains here is this pane's
 * binding to that store: the SDK path a start needs, and the words a finished
 * job is announced in.
 * ---------------------------------------------------------------------- */

// Re-exported so the surfaces that already read the job model through this
// module keep working. Only what they actually import: adding the rest back
// would be a second public surface for the same store.
export type { InstallJob } from "@/hooks/download-store";
export {
  applyProgress,
  failedRung,
  isWaiting,
  jobFraction,
  phaseRungs,
} from "@/hooks/download-store";

export interface InstallQueue {
  /** Every job, newest first. Terminal jobs stay until they are dismissed. */
  jobs: InstallJob[];
  /** Jobs still doing work. */
  active: InstallJob[];
  byPackage: Record<string, InstallJob>;
  start: (pkg: string) => Promise<void>;
  cancel: (pkg: string) => Promise<void>;
  cancelAll: () => Promise<void>;
  dismiss: (pkg: string) => void;
  /** Announcements for the live region, newest last. */
  announcement: { text: string; at: number } | null;
}

export interface InstallQueueOptions {
  sdkPath: string | null;
  /** Called after a package finishes so the catalogue can reread itself. */
  onFinished?: (pkg: string) => void;
  /** Copy for the live region. Kept out of this hook so strings stay in i18n. */
  say?: (kind: DownloadEvent, pkg: string, error?: string) => string;
}

export function useInstallQueue({
  sdkPath,
  onFinished,
  say,
}: InstallQueueOptions): InstallQueue {
  const { jobs, active, byPackage } = useDownloads();
  const [announcement, setAnnouncement] = useState<{
    text: string;
    at: number;
  } | null>(null);

  // Held in refs and read at call time, so re-rendering with a new callback
  // never re-subscribes and never drops an event in the gap.
  const finished = useRef(onFinished);
  finished.current = onFinished;
  const speak = useRef(say);
  speak.current = say;

  useEffect(
    () =>
      watchDownloads((kind, pkg, error) => {
        const text = speak.current?.(kind, pkg, error);
        if (text) setAnnouncement({ text, at: Date.now() });
        // A start changes nothing about what is installed; every other
        // transition means the catalogue has to be reread.
        if (kind !== "started") finished.current?.(pkg);
      }),
    [],
  );

  const start = useCallback(
    (pkg: string) => startDownload(pkg, sdkPath),
    [sdkPath],
  );

  return {
    jobs,
    active,
    byPackage,
    start,
    cancel: cancelDownload,
    cancelAll: cancelAllDownloads,
    dismiss: dismissDownload,
    announcement,
  };
}

/* -------------------------------------------------------------------------
 * Uninstall guard
 * ---------------------------------------------------------------------- */

export interface DependentsResult {
  state: LoadState;
  dependents: ImageDependent[];
  error: string | null;
}

/**
 * Which devices break if a package is removed.
 *
 * Removing an image bricks every AVD built on it, so this runs BEFORE the
 * destructive call and its result is shown by name. `null` disables the read.
 */
export function useImageDependents(pkg: string | null): DependentsResult {
  const [state, setState] = useState<LoadState>("loading");
  const [dependents, setDependents] = useState<ImageDependent[]>([]);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!pkg) {
      setState("loading");
      setDependents([]);
      setError(null);
      return;
    }
    let live = true;
    setState("loading");
    setError(null);
    invokeList<ImageDependent>("image_dependents_cmd", { package: pkg })
      .then((rows) => {
        if (!live) return;
        setDependents(rows);
        setState("ready");
      })
      .catch((err) => {
        if (!live) return;
        setError(String(err));
        setState("error");
      });
    return () => {
      live = false;
    };
  }, [pkg]);

  return { state, dependents, error };
}

/* -------------------------------------------------------------------------
 * Licences
 * ---------------------------------------------------------------------- */

export interface LicenceLedger {
  licences: LicenseStatus[];
  state: LoadState;
  error: string | null;
  accepted: number;
  pending: number;
  refresh: () => Promise<void>;
  accept: (licence: LicenseStatus) => Promise<void>;
  revoke: (licence: LicenseStatus) => Promise<void>;
  /** The licence id currently being written, so its row can say so. */
  writing: string | null;
}

/**
 * The licence ledger.
 *
 * Without an accepted `<sdk>/licenses/<id>` file, Gradle and Android Studio
 * refuse to use this SDK at all, which would quietly undo the whole point of a
 * self-contained SDK. `enabled` keeps the (networked) read off the critical
 * path until something actually asks for it.
 */
export function useLicences(
  sdkPath: string | null,
  enabled: boolean,
): LicenceLedger {
  const [licences, setLicences] = useState<LicenseStatus[]>([]);
  const [state, setState] = useState<LoadState>("loading");
  const [error, setError] = useState<string | null>(null);
  const [writing, setWriting] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    if (!sdkPath) return;
    setState("loading");
    setError(null);
    try {
      setLicences(
        await invokeList<LicenseStatus>("list_sdk_licenses_cmd", { sdkPath }),
      );
      setState("ready");
    } catch (err) {
      setError(String(err));
      setState("error");
    }
  }, [sdkPath]);

  useEffect(() => {
    if (!enabled || !sdkPath) return;
    void refresh();
  }, [enabled, sdkPath, refresh]);

  const accept = useCallback(
    async (licence: LicenseStatus) => {
      if (!sdkPath) return;
      setWriting(licence.id);
      try {
        // The hash is taken over exactly these bytes, so the text goes back
        // verbatim — never a trimmed or re-wrapped copy.
        await invoke<string>("accept_sdk_license_cmd", {
          sdkPath,
          id: licence.id,
          licenseType: licence.license_type,
          text: licence.text,
        });
        setLicences((prev) =>
          prev.map((row) =>
            row.id === licence.id ? { ...row, accepted: true } : row,
          ),
        );
      } catch (err) {
        setError(String(err));
      } finally {
        setWriting(null);
      }
    },
    [sdkPath],
  );

  const revoke = useCallback(
    async (licence: LicenseStatus) => {
      if (!sdkPath) return;
      setWriting(licence.id);
      try {
        await invoke("revoke_sdk_license_cmd", { sdkPath, id: licence.id });
        setLicences((prev) =>
          prev.map((row) =>
            row.id === licence.id ? { ...row, accepted: false } : row,
          ),
        );
      } catch (err) {
        setError(String(err));
      } finally {
        setWriting(null);
      }
    },
    [sdkPath],
  );

  const accepted = licences.filter((row) => row.accepted).length;

  return {
    licences,
    state,
    error,
    accepted,
    pending: licences.length - accepted,
    refresh,
    accept,
    revoke,
    writing,
  };
}
