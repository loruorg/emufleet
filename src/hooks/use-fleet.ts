"use client";

import { invoke } from "@tauri-apps/api/core";
import { writeImage } from "@tauri-apps/plugin-clipboard-manager";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { captureDirectory, startHeadless } from "@/hooks/use-settings";
import i18n from "@/i18n";
import { invokeList } from "@/lib/ipc";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import type { Screenshot } from "@/types/capture";
import type { Device, DevicePreset, DeviceStatus } from "@/types/device";
import type {
  DeviceActionFeedback,
  DeviceOperation,
} from "@/types/fleet-motion";

/**
 * Fleet-level helpers the canvas needs beyond the fleet store
 * (`@/hooks/use-devices`, which also holds the catalog error and warning):
 * presets, announcements of status changes for assistive tech, and the
 * device actions.
 */

/* -------------------------------------------------------------------------
 * Presets — where a stopped device's resolution comes from
 * ---------------------------------------------------------------------- */

let presetPromise: Promise<DevicePreset[]> | null = null;

function loadPresets(): Promise<DevicePreset[]> {
  presetPromise ??= invokeList<DevicePreset>("list_device_presets").catch(
    () => [],
  );
  return presetPromise;
}

/**
 * The device catalog, by preset id.
 *
 * A stopped device has no frame to measure, so its resolution comes from the
 * preset it was created against. Fetched once per session and shared.
 */
export function useDevicePresets(): Record<string, DevicePreset> {
  const [presets, setPresets] = useState<Record<string, DevicePreset>>({});

  useEffect(() => {
    let live = true;
    void loadPresets().then((list) => {
      if (!live) return;
      const byId: Record<string, DevicePreset> = {};
      for (const preset of list) byId[preset.id] = preset;
      setPresets(byId);
    });
    return () => {
      live = false;
    };
  }, []);

  return presets;
}

/** Pull a sentence out of whatever `invoke` rejected with. */
export function messageOf(failure: unknown): string {
  if (typeof failure === "string") return failure;
  if (failure instanceof Error) return failure.message;
  if (failure && typeof failure === "object" && "message" in failure) {
    const message = (failure as { message: unknown }).message;
    if (typeof message === "string") return message;
  }
  return String(failure);
}

/* -------------------------------------------------------------------------
 * Announcements
 * ---------------------------------------------------------------------- */

/**
 * A sentence for the canvas's live region whenever a device changes state.
 *
 * Only transitions are announced, never the initial roster: reading thirty
 * device names aloud the moment the app opens is noise, not information.
 */
export function useFleetAnnouncer(devices: Device[]): string {
  const { t } = useTranslation();
  const previous = useRef<Map<string, DeviceStatus> | null>(null);
  const [message, setMessage] = useState("");

  useEffect(() => {
    const now = new Map(devices.map((device) => [device.id, device.status]));
    const before = previous.current;
    previous.current = now;
    if (!before) return;

    const changes: string[] = [];
    for (const device of devices) {
      const was = before.get(device.id);
      if (was === undefined || was === device.status) continue;
      changes.push(
        t(`canvas.live.${device.status}`, {
          name: device.display_name,
          detail: device.error_message ?? "",
        }),
      );
    }
    if (changes.length > 0) setMessage(changes.slice(0, 3).join(". "));
  }, [devices, t]);

  return message;
}

/* -------------------------------------------------------------------------
 * Actions
 * ---------------------------------------------------------------------- */

export interface DeviceActions {
  start: (device: Device) => Promise<void>;
  stop: (device: Device) => Promise<void>;
  /** Reboot the guest. The device keeps its record, stream and route. */
  restart: (device: Device) => Promise<void>;
  rename: (device: Device, name: string) => Promise<boolean>;
  /** Delete the device and its files. Resolves `true` when it is gone. */
  remove: (device: Device) => Promise<boolean>;
  screenshot: (device: Device) => Promise<void>;
  /** Ids with a call in flight, on every surface, so none can send it twice. */
  busy: ReadonlySet<string>;
  /** Command feedback is separate from the device's observed lifecycle state. */
  feedback: ReadonlyMap<string, DeviceActionFeedback>;
}

/**
 * The command state every surface shares. The fleet card, the device screen
 * and the palette read the same busy set, so a second surface cannot start
 * a device the first one is starting.
 */
interface ActionState {
  busy: ReadonlySet<string>;
  feedback: ReadonlyMap<string, DeviceActionFeedback>;
}

let actionState: ActionState = { busy: new Set(), feedback: new Map() };
const actionListeners = new Set<() => void>();
/** Set in the same turn as the call, before React paints the busy state. */
const inFlight = new Set<string>();
const settleTimers = new Map<string, number>();

function writeActions(change: (state: ActionState) => ActionState) {
  actionState = change(actionState);
  for (const listener of actionListeners) listener();
}

function subscribeActions(listener: () => void) {
  actionListeners.add(listener);
  return () => {
    actionListeners.delete(listener);
  };
}

function setFeedback(id: string, feedback: DeviceActionFeedback | null) {
  writeActions((state) => {
    const next = new Map(state.feedback);
    if (feedback) next.set(id, feedback);
    else next.delete(id);
    return { ...state, feedback: next };
  });
}

function setBusy(id: string, busy: boolean) {
  writeActions((state) => {
    const next = new Set(state.busy);
    if (busy) next.add(id);
    else next.delete(id);
    return { ...state, busy: next };
  });
}

/**
 * Run one device command with its pending mark, and report a failure.
 * Resolves `true` when the command succeeded.
 */
async function runAction(
  device: Device,
  operation: DeviceOperation,
  work: () => Promise<void>,
  failure: string,
): Promise<boolean> {
  if (inFlight.has(device.id)) return false;
  inFlight.add(device.id);
  const timer = settleTimers.get(device.id);
  if (timer !== undefined) window.clearTimeout(timer);
  settleTimers.delete(device.id);
  setBusy(device.id, true);
  setFeedback(device.id, { operation, phase: "pending" });
  try {
    await work();
    const completed: DeviceActionFeedback = { operation, phase: "complete" };
    setFeedback(device.id, completed);
    settleTimers.set(
      device.id,
      window.setTimeout(() => {
        settleTimers.delete(device.id);
        if (actionState.feedback.get(device.id) === completed) {
          setFeedback(device.id, null);
        }
      }, 1200),
    );
    return true;
  } catch (error) {
    showErrorToast(
      i18n.t(failure, { name: device.display_name }),
      messageOf(error),
    );
    setFeedback(device.id, null);
    return false;
  } finally {
    inFlight.delete(device.id);
    setBusy(device.id, false);
  }
}

/**
 * Device commands, with the failure surfaced and one busy state shared by
 * every surface.
 */
export function useDeviceActions(refresh: () => Promise<void>): DeviceActions {
  const { t } = useTranslation();
  const state = useSyncExternalStore(
    subscribeActions,
    () => actionState,
    () => actionState,
  );

  const start = useCallback(
    async (device: Device) => {
      await runAction(
        device,
        "start",
        async () => {
          await invoke("start_device", {
            id: device.id,
            headless: startHeadless(),
          });
          await refresh();
        },
        "canvas.toast.startFailed",
      );
    },
    [refresh],
  );

  const stop = useCallback(
    async (device: Device) => {
      await runAction(
        device,
        "stop",
        async () => {
          await invoke("stop_device", { id: device.id });
          await refresh();
        },
        "canvas.toast.stopFailed",
      );
    },
    [refresh],
  );

  const restart = useCallback(
    async (device: Device) => {
      await runAction(
        device,
        "restart",
        async () => {
          await invoke("restart_device", { id: device.id });
          await refresh();
        },
        "phone.menu.restartFailed",
      );
    },
    [refresh],
  );

  const rename = useCallback(
    (device: Device, name: string) =>
      runAction(
        device,
        "rename",
        async () => {
          await invoke("rename_device", { id: device.id, name });
          await refresh();
        },
        "phone.menu.renameFailed",
      ),
    [refresh],
  );

  const remove = useCallback(
    (device: Device) =>
      runAction(
        device,
        "delete",
        async () => {
          await invoke("delete_device", { id: device.id });
          await refresh();
        },
        "phone.menu.deleteFailed",
      ),
    [refresh],
  );

  const screenshot = useCallback(
    async (device: Device) => {
      await runAction(
        device,
        "screenshot",
        async () => {
          const shot = await invoke<Screenshot>("take_screenshot", {
            id: device.id,
            options: {
              save: true,
              inline: false,
              directory: captureDirectory(),
            },
          });
          shotToast(
            t("canvas.toast.shotSaved", { name: device.display_name }),
            shot.path,
          );
        },
        "canvas.toast.shotFailed",
      );
    },
    [t],
  );

  return {
    start,
    stop,
    restart,
    rename,
    remove,
    screenshot,
    busy: state.busy,
    feedback: state.feedback,
  };
}

/** A saved screenshot, with Reveal and Copy beside its path. */
function shotToast(message: string, path: string | null) {
  if (!path) {
    showSuccessToast(message);
    return;
  }
  const fail = (error: unknown) =>
    showErrorToast(i18n.t("phone.shot.actionFailed"), messageOf(error));
  toast.success(message, {
    description: path,
    action: {
      label: i18n.t("phone.shot.reveal"),
      onClick: () => void revealItemInDir(path).catch(fail),
    },
    cancel: {
      label: i18n.t("phone.shot.copy"),
      onClick: () =>
        void writeImage(path)
          .then(() => showSuccessToast(i18n.t("phone.shot.copied")))
          .catch(fail),
    },
  });
}
