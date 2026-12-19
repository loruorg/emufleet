"use client";

/**
 * What this machine can actually do, measured rather than assumed.
 *
 * This is the most load-bearing screen in the app and it does not look it. An
 * unaccelerated host runs every guest on an emulated CPU: boots take minutes
 * and read as a hung device, and until now nothing in the product said so. So
 * the acceleration verdict is fetched first, kept, and stated plainly.
 *
 * Four backend answers, gathered together because a report assembled from
 * moments that disagree is worse than a slow one:
 *
 * - `host_capabilities` — acceleration, renderer, CPU, emulator revision,
 *   warnings. Its `gpu` field is the same struct `recommended_gpu_mode`
 *   returns from the same cached probe, so that command is deliberately not
 *   called as well; one probe, one answer.
 * - `emulator_features` — the shipped `advancedFeatures.ini`, read at runtime.
 *   Every flag is three-valued: absent means unknown, never off.
 * - `sdk_host_support_cmd` — whether Google publishes the archives this host
 *   needs. It can reach the network, so a failure falls back to
 *   `sdk_host_support_offline_cmd` and the report says which one answered.
 * - `list_installed_images_cmd` — what the SDK actually weighs, since nothing
 *   reports a directory size and system images are nearly all of it.
 *
 * Every field carries its own failure. A probe that could not answer renders
 * as an unknown with a reason, never as a confident zero.
 */

import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";

import { invokeList } from "@/lib/ipc";
import type { EmulatorFeatures, HostCapabilities } from "@/types/host";
import type { HostSupport, SystemImage } from "@/types/sdk";

/** What the SDK weighs, measured from the images that are installed in it. */
export interface InstalledImages {
  count: number;
  /** Sum of `size_bytes` over installed images; images with no size are skipped. */
  bytes: number;
  /** True when at least one installed image reported no size. */
  partial: boolean;
}

export interface HostReport {
  capabilities: HostCapabilities | null;
  capabilitiesError: string | null;
  features: EmulatorFeatures | null;
  featuresError: string | null;
  support: HostSupport | null;
  /** True when the live check failed and the built-in table answered instead. */
  supportOffline: boolean;
  supportError: string | null;
  images: InstalledImages | null;
  imagesError: string | null;
  /** Epoch milliseconds of the last completed sweep, or null before the first. */
  measuredAt: number | null;
}

const EMPTY: HostReport = {
  capabilities: null,
  capabilitiesError: null,
  features: null,
  featuresError: null,
  support: null,
  supportOffline: false,
  supportError: null,
  images: null,
  imagesError: null,
  measuredAt: null,
};

export interface HostResource {
  report: HostReport;
  /** True while a sweep is in flight, including the first one. */
  loading: boolean;
  /** Re-measure. The Rust side caches its probes, so this is cheap after the first. */
  refresh: () => Promise<void>;
}

/**
 * The host report.
 *
 * `sdkPath` is only needed for the installed-image measurement; the rest is
 * answered with no SDK at all, which is exactly the case where a user most
 * needs to be told their host cannot accelerate anything.
 */
export function useHost(sdkPath: string | null): HostResource {
  const [report, setReport] = useState<HostReport>(EMPTY);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    let live = true;
    setLoading(true);
    void sweep(sdkPath).then((next) => {
      if (!live) return;
      setReport(next);
      setLoading(false);
    });
    return () => {
      live = false;
    };
  }, [sdkPath]);

  // Re-measuring is the same sweep, run again on demand. It is a plain call
  // rather than a counter in the effect's dependencies, so "measure again"
  // means exactly one more sweep, whatever else re-renders in between.
  const refresh = useCallback(async () => {
    setLoading(true);
    const next = await sweep(sdkPath);
    setReport(next);
    setLoading(false);
  }, [sdkPath]);

  return { report, loading, refresh };
}

/** One pass over every probe. Nothing here throws: each field carries its own failure. */
async function sweep(sdkPath: string | null): Promise<HostReport> {
  const [capabilities, features, support, images] = await Promise.all([
    invoke<HostCapabilities>("host_capabilities").then(
      (value) => ({ ok: true as const, value }),
      (reason: unknown) => ({ ok: false as const, reason: String(reason) }),
    ),
    invoke<EmulatorFeatures>("emulator_features").then(
      (value) => ({ ok: true as const, value }),
      (reason: unknown) => ({ ok: false as const, reason: String(reason) }),
    ),
    readSupport(),
    readImages(sdkPath),
  ]);

  return {
    capabilities: capabilities.ok ? capabilities.value : null,
    capabilitiesError: capabilities.ok ? null : capabilities.reason,
    features: features.ok ? features.value : null,
    featuresError: features.ok ? null : features.reason,
    support: support.value,
    supportOffline: support.offline,
    supportError: support.error,
    images: images.value,
    imagesError: images.error,
    measuredAt: Date.now(),
  };
}

/**
 * Host support, with the offline table as the fallback.
 *
 * The live command reads a manifest, so it fails on a machine with no network
 * — which must not leave the report blank, because the built-in table already
 * knows the two cases that matter: there is no linux/aarch64 emulator build,
 * and the Linux platform-tools archive is x86-64 only.
 */
async function readSupport(): Promise<{
  value: HostSupport | null;
  offline: boolean;
  error: string | null;
}> {
  try {
    return {
      value: await invoke<HostSupport>("sdk_host_support_cmd"),
      offline: false,
      error: null,
    };
  } catch (reason) {
    try {
      return {
        value: await invoke<HostSupport>("sdk_host_support_offline_cmd"),
        offline: true,
        error: null,
      };
    } catch {
      return { value: null, offline: false, error: String(reason) };
    }
  }
}

/** What the installed system images weigh. Null when there is no SDK to walk. */
async function readImages(
  sdkPath: string | null,
): Promise<{ value: InstalledImages | null; error: string | null }> {
  if (!sdkPath) return { value: null, error: null };
  try {
    const images = await invokeList<SystemImage>("list_installed_images_cmd", {
      sdkPath,
    });
    let bytes = 0;
    let partial = false;
    for (const image of images) {
      if (typeof image.size_bytes === "number") bytes += image.size_bytes;
      else partial = true;
    }
    return { value: { count: images.length, bytes, partial }, error: null };
  } catch (reason) {
    return { value: null, error: String(reason) };
  }
}
