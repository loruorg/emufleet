"use client";

import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import { buildFacets, type FormFactor } from "@/components/create/facets";
import { defaultDeviceName } from "@/components/create/geometry";
import {
  clamp,
  coresCeiling,
  DEFAULT_CORES,
  DEFAULT_STORAGE_GB,
  hostThreads,
  MIN_CORES,
  ramCeilingMb,
  ramChoices,
  ramFloorMb,
  storageBytes,
} from "@/components/create/hardware";
import {
  gpuResource,
  hostLimitsResource,
  knownVerdict,
  type Phase,
  patchCreation,
  patchDraft,
  presetsResource,
  readState,
  useCreateState,
  verdictsResource,
  watchInstalls,
} from "@/components/create/store";
import { installedImages, useRead } from "@/components/images/library-store";
import { messageOf } from "@/components/inspector/device/resource";
import {
  type Route,
  type TabId,
  useShell,
} from "@/components/shell/shell-context";
import { bootNewDevice } from "@/hooks/new-device";
import { useDevices } from "@/hooks/use-devices";
import { setDeviceFolder } from "@/hooks/use-folder";
import { type DefaultBootMode, useAppSettings } from "@/hooks/use-settings";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import type { DeviceHardware, HardwareLimits } from "@/types/avd";
import type { Device, DevicePreset } from "@/types/device";
import type { AbiVerdict, GpuRecommendation } from "@/types/host";
import {
  canCreateDeviceFrom,
  imageKey,
  levelKind,
  type SystemImage,
} from "@/types/sdk";

/* -------------------------------------------------------------------------
 * Steps and navigation
 * ---------------------------------------------------------------------- */

export type StepId = "form" | "model" | "version" | "details";
export const STEPS: readonly StepId[] = ["form", "model", "version", "details"];

/** The stack screen of each step, over the root of the Add tab. */
export const STEP_SCREEN: Record<StepId, string> = {
  form: "create.form",
  model: "create.model",
  version: "create.version",
  details: "create.details",
};

let pushSerial = 0;

/**
 * Move to a step. A step already on the stack is popped back to, so Back and
 * a jump from the summary never build a second copy of the same screen.
 */
export function useStepNav() {
  const { stacks, push, pop } = useShell();
  const stack = stacks.create;
  return useCallback(
    (step: StepId) => {
      const screen = STEP_SCREEN[step];
      const at = stack.findIndex((route) => route.screen === screen);
      if (at >= 0) {
        for (let index = stack.length - 1; index > at; index -= 1) pop();
        return;
      }
      pushSerial += 1;
      push(screen, { n: String(pushSerial) });
    },
    [stack, push, pop],
  );
}

/**
 * Whether a step's screen is the one in front, and whether it is still on the
 * stack at all. A popped screen is drawn once more while it slides out; it is
 * not `live`, so it skips building a WebGL context for 300 ms.
 */
export function useStepPresence(screen: string, serial: string) {
  const { tab, stacks } = useShell();
  const stack = stacks.create;
  const visible = useDocumentVisible();
  const top = stack.at(-1);
  // The first step can be pushed from outside, without a serial.
  const isThis = (route: Route) =>
    route.screen === screen && (route.params.n ?? "") === serial;
  return {
    live: stack.some(isThis),
    onTop: visible && tab === "create" && top !== undefined && isThis(top),
  };
}

function useDocumentVisible(): boolean {
  const [visible, setVisible] = useState(true);
  useEffect(() => {
    const sync = () => setVisible(!document.hidden);
    sync();
    document.addEventListener("visibilitychange", sync);
    return () => document.removeEventListener("visibilitychange", sync);
  }, []);
  return visible;
}

/* -------------------------------------------------------------------------
 * Images
 * ---------------------------------------------------------------------- */

export interface ImageRow {
  image: SystemImage;
  key: string;
  verdict: AbiVerdict | null;
  /** True when `create_device` would refuse this ABI on this host. */
  blocked: boolean;
}

const TAG_ORDER = ["google_apis_playstore", "google_apis", "default"];

/** Play Store first, then Google APIs, then AOSP; 16 KB page builds after. */
export function tagRank(tag: string): number {
  const base = tag.replace(/_ps16k$/, "");
  const at = TAG_ORDER.indexOf(base);
  return (at === -1 ? TAG_ORDER.length : at) * 2 + (base === tag ? 0 : 1);
}

/** Plain levels first, then minor releases and extensions, previews last. */
const KIND_ORDER = ["plain", "minor", "extension", "preview"] as const;

export function compareImages(a: ImageRow, b: ImageRow): number {
  if (a.blocked !== b.blocked) return a.blocked ? 1 : -1;
  const kind =
    KIND_ORDER.indexOf(levelKind(a.image)) -
    KIND_ORDER.indexOf(levelKind(b.image));
  if (kind !== 0) return kind;
  const api = (b.image.api_major ?? 0) - (a.image.api_major ?? 0);
  if (api !== 0) return api;
  const tag = tagRank(a.image.tag) - tagRank(b.image.tag);
  if (tag !== 0) return tag;
  return a.key.localeCompare(b.key);
}

export function verdictKey(abis: Iterable<string>): string {
  return [...new Set(abis)].sort().join(",");
}

/** A readable name for an image tag. Unknown tags are shown as they are. */
export function tagLabel(tag: string, t: TFunction): string {
  const base = tag.replace(/_ps16k$/, "");
  const known = TAG_ORDER.includes(base) || base.endsWith("_atd");
  const name = known ? t(`create.tag.${base}`) : base;
  return base === tag ? name : t("create.tag.pages16k", { name });
}

/* -------------------------------------------------------------------------
 * Models
 * ---------------------------------------------------------------------- */

/** Newest first. A stable sort, so the catalog's own order holds within a year. */
export function newestFirst(presets: readonly DevicePreset[]): DevicePreset[] {
  return [...presets].sort((a, b) => b.year - a.year);
}

/**
 * The model a form factor starts on: the newest Google device of that form,
 * and of those the shortest name, which is the base model rather than the
 * Pro or XL. Another brand stands in when Google makes none.
 */
export function defaultModel(
  presets: readonly DevicePreset[],
  form: FormFactor,
): DevicePreset | null {
  const pool = presets.filter((preset) => preset.form_factor === form);
  const google = pool.filter(
    (preset) => preset.brand.toLowerCase() === "google",
  );
  const from = google.length > 0 ? google : pool;
  let best: DevicePreset | null = null;
  for (const preset of from) {
    if (
      !best ||
      preset.year > best.year ||
      (preset.year === best.year &&
        preset.display_name.length < best.display_name.length)
    ) {
      best = preset;
    }
  }
  return best;
}

/* -------------------------------------------------------------------------
 * The resolved flow: every choice, with its default filled in
 * ---------------------------------------------------------------------- */

export interface Hardware {
  ramMb: number;
  ramFloor: number;
  ramCeiling: number;
  ramChoices: number[];
  /** The value creation writes when RAM is left alone, before the emulator's floor. */
  presetRamMb: number;
  cores: number;
  coresMax: number;
  hostThreads: number | null;
  storageGb: number;
  /** True when a value differs from what creation writes by itself. */
  changed: boolean;
}

export interface Flow {
  presets: DevicePreset[];
  facets: ReturnType<typeof buildFacets>;
  presetsLoading: boolean;
  presetsError: string | null;
  reloadPresets: () => void;
  form: FormFactor;
  preset: DevicePreset | null;
  sdkPath: string | null;
  sdkReady: boolean;
  images: ImageRow[];
  imagesLoading: boolean;
  imagesError: string | null;
  reloadImages: () => void;
  image: ImageRow | null;
  gpu: GpuRecommendation | null;
  name: string;
  hardware: Hardware;
  /** Why Create cannot run, or null. */
  blocker: string | null;
  /** The step that resolves the blocker. */
  blockerStep: StepId | null;
  submit: () => void;
}

interface ShellLink {
  refresh: () => Promise<void>;
  popToRoot: () => void;
  openDevice: (id: string) => void;
  tab: TabId;
}

/** The newest shell callbacks, for a create that outlives the screen it started on. */
let link: ShellLink | null = null;

export function useCreateFlow(): Flow {
  const { t } = useTranslation();
  const { sdk, refresh, popToRoot, openDevice, tab } = useShell();
  const devices = useDevices();
  const { draft, creation } = useCreateState();
  const { bootPolicy } = useAppSettings();
  const sdkPath = sdk?.sdk_path ?? null;

  useEffect(() => {
    link = { refresh, popToRoot, openDevice, tab };
  }, [refresh, popToRoot, openDevice, tab]);

  useEffect(watchInstalls, []);

  const presetsEntry = presetsResource.useEntry("catalog", 0);
  const installedRead = useRead(installedImages, sdkPath);
  const gpuEntry = gpuResource.useEntry("host", 0);
  const hostLimits = hostLimitsResource.useEntry("host", 0).data ?? null;

  const presets = useMemo(
    () => newestFirst(presetsEntry.data ?? []),
    [presetsEntry.data],
  );
  const facets = useMemo(() => buildFacets(presets), [presets]);

  const installed = useMemo(
    () => installedRead.data?.filter(canCreateDeviceFrom) ?? null,
    [installedRead.data],
  );
  const abiKey = useMemo(
    () => verdictKey((installed ?? []).map((image) => image.abi)),
    [installed],
  );
  const verdictsEntry = verdictsResource.useEntry(abiKey || null, 0);
  const verdicts = verdictsEntry.data;

  const images = useMemo<ImageRow[]>(
    () =>
      (installed ?? [])
        .map((image) => {
          const verdict = verdicts?.[image.abi] ?? knownVerdict(image.abi);
          return {
            image,
            key: imageKey(image),
            verdict,
            blocked: verdict?.support === "unsupported",
          };
        })
        .sort(compareImages),
    [installed, verdicts],
  );

  const preset = useMemo(() => {
    const chosen = draft.presetId
      ? presets.find((row) => row.id === draft.presetId)
      : undefined;
    return chosen ?? defaultModel(presets, draft.form) ?? presets[0] ?? null;
  }, [presets, draft.presetId, draft.form]);
  const form = preset?.form_factor ?? draft.form;

  const image = useMemo(
    () =>
      images.find((row) => row.key === draft.imageKey && !row.blocked) ??
      images.find((row) => !row.blocked) ??
      null,
    [images, draft.imageKey],
  );

  const taken = useMemo(
    () => devices.map((device) => device.display_name),
    [devices],
  );
  const name = draft.nameDirty
    ? draft.name
    : preset
      ? defaultDeviceName(preset, taken)
      : "";

  const hardware = useMemo<Hardware>(() => {
    const api = image?.image.api_major ?? null;
    const floor = ramFloorMb(api, form);
    const ceiling = ramCeilingMb(
      image?.image.abi ?? null,
      hostLimits?.ram_max_mb ?? null,
      floor,
    );
    const presetRamMb = Math.min(preset?.ram_mb ?? 4096, ceiling);
    const coresMax = coresCeiling(hostLimits?.cores_max ?? null);
    return {
      ramMb: clamp(draft.ramMb ?? presetRamMb, floor, ceiling),
      ramFloor: floor,
      ramCeiling: ceiling,
      ramChoices: ramChoices(floor, ceiling, presetRamMb),
      presetRamMb,
      cores: clamp(draft.cores ?? DEFAULT_CORES, MIN_CORES, coresMax),
      coresMax,
      hostThreads: hostThreads(),
      storageGb: draft.storageGb ?? DEFAULT_STORAGE_GB,
      changed:
        draft.ramMb !== null ||
        draft.cores !== null ||
        (draft.storageGb ?? DEFAULT_STORAGE_GB) !== DEFAULT_STORAGE_GB,
    };
  }, [
    image,
    form,
    preset,
    draft.ramMb,
    draft.cores,
    draft.storageGb,
    hostLimits,
  ]);

  const presetsLoading =
    presetsEntry.data === null && presetsEntry.error === null;
  const imagesLoading =
    sdkPath !== null &&
    installedRead.data === null &&
    installedRead.error === null;
  const sdkReady = sdkPath !== null;

  let blocker: string | null = null;
  let blockerStep: StepId | null = null;
  if (presetsLoading) blocker = t("create.block.catalogLoading");
  else if (presetsEntry.error) {
    blocker = t("create.block.catalogFailed");
    blockerStep = "model";
  } else if (!preset) {
    blocker = t("create.block.noModel");
    blockerStep = "model";
  } else if (!sdkReady) {
    blocker = t("create.block.noSdk");
    blockerStep = "version";
  } else if (imagesLoading) blocker = t("create.block.imagesLoading");
  else if (installedRead.error) {
    blocker = t("create.block.imagesFailed");
    blockerStep = "version";
  } else if (!image) {
    blocker =
      images.length > 0
        ? t("create.block.noRunnable")
        : t("create.block.noImage");
    blockerStep = "version";
  } else if (name.trim().length === 0) {
    blocker = t("create.block.noName");
    blockerStep = "details";
  }

  const submit = useCallback(() => {
    if (!preset || !image || image.image.api_major === null) return;
    const trimmed = name.trim();
    if (trimmed.length === 0) return;
    void runCreate(
      {
        preset,
        image: image.image,
        bootPolicy,
        name: trimmed,
        ramMb: draft.ramMb !== null ? hardware.ramMb : null,
        cores: draft.cores !== null ? hardware.cores : null,
        storageGb:
          hardware.storageGb > DEFAULT_STORAGE_GB ? hardware.storageGb : null,
        folder: draft.folder,
      },
      t,
    );
  }, [
    preset,
    image,
    name,
    draft.ramMb,
    draft.cores,
    draft.folder,
    hardware,
    bootPolicy,
    t,
  ]);

  return {
    presets,
    facets,
    presetsLoading,
    presetsError: presetsEntry.error,
    reloadPresets: () => void presetsEntry.reload(),
    form,
    preset,
    sdkPath,
    sdkReady,
    images,
    imagesLoading,
    imagesError: installedRead.error,
    reloadImages: () => void installedImages.reload(),
    image,
    gpu: gpuEntry.data ?? null,
    name,
    hardware,
    blocker: creation.running ? null : blocker,
    blockerStep,
    submit,
  };
}

/* -------------------------------------------------------------------------
 * Creating
 * ---------------------------------------------------------------------- */

interface Plan {
  preset: DevicePreset;
  image: SystemImage;
  bootPolicy: DefaultBootMode;
  name: string;
  ramMb: number | null;
  cores: number | null;
  storageGb: number | null;
  folder: string | null;
}

/**
 * Write the AVD, apply what the user changed, start it without a window with
 * the "New devices boot" preference, then land on the device.
 *
 * `create_device` writes RAM, cores and a 6 GB data partition by itself, so
 * anything else is applied afterwards through the same commands the device
 * screen uses, clamped by the backend's own limits for the new device. A
 * never-booted AVD has no disk yet, so the storage step only patches
 * config.ini and erases nothing.
 */
async function runCreate(plan: Plan, t: TFunction): Promise<void> {
  if (readState().creation.running) return;
  const phases: Phase[] = ["create"];
  if (plan.ramMb !== null || plan.cores !== null) phases.push("hardware");
  if (plan.storageGb !== null) phases.push("storage");
  phases.push("start", "open");
  const name = plan.name;
  patchCreation({
    running: true,
    phases,
    at: 0,
    failure: null,
    createdId: null,
    name,
    announcement: t("create.run.announce", { name }),
  });

  let created: Device;
  try {
    created = await invoke<Device>("create_device", {
      args: {
        preset_id: plan.preset.id,
        display_name: name,
        // The full level: `36.1` makes a device on the 36.1 image, not 36.
        api_level: plan.image.api_level,
        abi: plan.image.abi,
        tag: plan.image.tag,
      },
    });
  } catch (cause) {
    const message = messageOf(cause);
    patchCreation({
      running: false,
      failure: message,
      announcement: t("create.run.failed", { name }),
    });
    showErrorToast(t("toasts.createFailed"), message);
    return;
  }

  const id = created.id;
  try {
    let at = 1;
    if (phases.includes("hardware")) {
      patchCreation({ at: at++ });
      await applyHardware(id, plan);
    }
    if (phases.includes("storage") && plan.storageGb !== null) {
      patchCreation({ at: at++ });
      await invoke("resize_disk", {
        id,
        targetBytes: storageBytes(plan.storageGb),
        allowWipe: false,
      });
    }
    patchCreation({ at });
    if (plan.folder !== null) await setDeviceFolder(id, plan.folder);
  } catch (cause) {
    const message = messageOf(cause);
    patchCreation({
      running: false,
      failure: t("create.run.partial", { name, message }),
      createdId: id,
      announcement: t("create.run.failed", { name }),
    });
    showErrorToast(t("toasts.createFailed"), message);
    await link?.refresh().catch(() => undefined);
    return;
  }

  showSuccessToast(t("toasts.emulatorCreated"), name);
  patchDraft({ nameDirty: false, name: "", folder: null });
  // The device exists; a start that fails leaves it there, stopped, and says
  // why. The device screen has Start.
  patchCreation({ at: phases.indexOf("start") });
  await bootNewDevice(id, plan.bootPolicy).catch((cause: unknown) =>
    showErrorToast(t("create.run.startFailed", { name }), messageOf(cause)),
  );
  patchCreation({ at: phases.indexOf("open") });
  await link?.refresh().catch(() => undefined);
  patchCreation({
    running: false,
    phases: [],
    at: 0,
    announcement: t("create.run.done", { name }),
  });
  if (link?.tab === "create") link.popToRoot();
  link?.openDevice(id);
}

async function applyHardware(id: string, plan: Plan): Promise<void> {
  const current = await invoke<DeviceHardware>("read_device_hardware", { id });
  const limits = await invoke<HardwareLimits>("device_hardware_limits", {
    id,
  }).catch(() => null);
  const settings = { ...current.settings };
  if (plan.ramMb !== null) {
    settings.ram_mb = limits
      ? clamp(plan.ramMb, limits.ram_min_mb, limits.ram_max_mb)
      : plan.ramMb;
  }
  if (plan.cores !== null) {
    settings.cores = limits
      ? clamp(plan.cores, limits.cores_min, limits.cores_max)
      : plan.cores;
  }
  await invoke("update_device_hardware", { id, settings });
}

/** Clear a failure and open the device a partial create left behind. */
export function openCreated(openDevice: (id: string) => void) {
  const id = readState().creation.createdId;
  if (!id) return;
  patchCreation({ failure: null, createdId: null });
  openDevice(id);
}

/** Pick a model; the form factor follows it. */
export function chooseModel(preset: DevicePreset) {
  patchDraft({ presetId: preset.id, form: preset.form_factor });
  patchCreation({ failure: null, createdId: null });
}

/** Pick a form factor; the model returns to that form's default. */
export function chooseForm(form: FormFactor) {
  // The draft's form always follows its model, so the same form keeps the model.
  if (readState().draft.form === form) return;
  patchDraft({ form, presetId: null });
  patchCreation({ failure: null, createdId: null });
}
