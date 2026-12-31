"use client";

import { invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";

import { ALL_BRANDS, type FormFactor } from "@/components/create/facets";
import { createResource } from "@/components/inspector/device/resource";
import { watchDownloads } from "@/hooks/download-store";
import { PRESETS_COMMAND } from "@/hooks/use-presets";
import { invokeList } from "@/lib/ipc";
import type { DevicePreset } from "@/types/device";
import type { AbiVerdict, GpuRecommendation } from "@/types/host";
import type { HostLimits } from "@/types/limits";

/**
 * The create flow's shared state.
 *
 * The four steps are four screens on the create tab's stack, and the stack
 * renders each of them on its own, so the choices cannot live in any one of
 * them. They live here, at module scope: Back keeps them, a failed create
 * keeps them, and leaving the tab keeps them.
 */

/* -------------------------------------------------------------------------
 * Backend reads, shared by every step
 * ---------------------------------------------------------------------- */

// The image lists are shared with the library: `installedImages` and
// `useCatalogue` in `@/components/images/library-store`.
export const IMAGES_COMMAND = "list_installed_images_cmd";
export const CATALOGUE_COMMAND = "list_images_detailed_cmd";
export { PRESETS_COMMAND };

export const presetsResource = createResource<DevicePreset[]>(() =>
  invokeList<DevicePreset>(PRESETS_COMMAND),
);

/** What this computer allows one new device: RAM and core ceilings. */
export const hostLimitsResource = createResource<HostLimits | null>(() =>
  invoke<HostLimits | null>("host_limits_cmd").catch(() => null),
);

/**
 * One verdict per ABI, keyed by the sorted ABI list. A verdict that cannot be
 * read is left out: "unknown" is not "unsupported", and the backend keeps the
 * final say at creation.
 */
const knownVerdicts: Record<string, AbiVerdict> = {};

/** A verdict already read under any key, so a new ABI list never unblocks a known one. */
export function knownVerdict(abi: string): AbiVerdict | null {
  return knownVerdicts[abi] ?? null;
}

export const verdictsResource = createResource<Record<string, AbiVerdict>>(
  async (key) => {
    const abis = key.split(",").filter(Boolean);
    const answers = await Promise.all(
      abis.map((abi) =>
        invoke<AbiVerdict | null>("abi_supported_on_host", { abi }).catch(
          () => null,
        ),
      ),
    );
    const out: Record<string, AbiVerdict> = {};
    for (const answer of answers) {
      if (!answer?.abi) continue;
      out[answer.abi] = answer;
      knownVerdicts[answer.abi] = answer;
    }
    return out;
  },
);

/** What `hw.gpu.mode` will be frozen to in config.ini. */
export const gpuResource = createResource<GpuRecommendation | null>(() =>
  invoke<GpuRecommendation | null>("recommended_gpu_mode"),
);

/* -------------------------------------------------------------------------
 * The draft
 * ---------------------------------------------------------------------- */

export interface Draft {
  form: FormFactor;
  /** Null follows the default model for `form`. */
  presetId: string | null;
  /** Null follows the newest installed image. */
  imageKey: string | null;
  name: string;
  /** True once the user typed a name; until then it follows the model. */
  nameDirty: boolean;
  /** Null keeps the value creation writes by itself. */
  ramMb: number | null;
  storageGb: number | null;
  cores: number | null;
  /** A folder of this computer that the new device gets. */
  folder: string | null;
  query: string;
  brand: string;
  advanced: boolean;
  /** A package downloaded from the version step, picked when it lands. */
  wanted: { pkg: string; key: string } | null;
}

export type Phase = "create" | "hardware" | "storage" | "start" | "open";

export interface Creation {
  running: boolean;
  phases: Phase[];
  /** Index into `phases` of the step in progress. */
  at: number;
  failure: string | null;
  /** Set when the AVD was written but a later step failed. */
  createdId: string | null;
  name: string;
  announcement: string;
}

interface State {
  draft: Draft;
  creation: Creation;
}

const INITIAL: State = {
  draft: {
    form: "phone",
    presetId: null,
    imageKey: null,
    name: "",
    nameDirty: false,
    ramMb: null,
    storageGb: null,
    cores: null,
    folder: null,
    query: "",
    brand: ALL_BRANDS,
    advanced: false,
    wanted: null,
  },
  creation: {
    running: false,
    phases: [],
    at: 0,
    failure: null,
    createdId: null,
    name: "",
    announcement: "",
  },
};

let state: State = INITIAL;
const listeners = new Set<() => void>();

function emit() {
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function readState(): State {
  return state;
}

export function useCreateState(): State {
  return useSyncExternalStore(subscribe, readState, () => INITIAL);
}

export function patchDraft(patch: Partial<Draft>) {
  state = { ...state, draft: { ...state.draft, ...patch } };
  emit();
}

export function patchCreation(patch: Partial<Creation>) {
  state = { ...state, creation: { ...state.creation, ...patch } };
  emit();
}

/* -------------------------------------------------------------------------
 * Downloads started here
 * ---------------------------------------------------------------------- */

let watching = false;

/**
 * Pick the image the user downloaded from the version step when it lands.
 * The image lists reread themselves (`library-store`).
 */
export function watchInstalls() {
  if (watching) return;
  watching = true;
  watchDownloads((kind, pkg) => {
    if (kind !== "finished") return;
    const wanted = state.draft.wanted;
    if (wanted?.pkg === pkg) {
      patchDraft({ imageKey: wanted.key, wanted: null });
    }
  });
}
