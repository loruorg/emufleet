"use client";

import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { useEffect, useRef, useState } from "react";

import {
  looksInstallable,
  planSources,
  runInstallSets,
} from "@/components/inspector/apps/install-store";
import { messageOf } from "@/hooks/use-fleet";
import i18n from "@/i18n";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import type { Device } from "@/types/device";
import type { Copied, ImportPlan } from "@/types/extras";

/**
 * Files dropped on a device that are not apps. Photos and videos go to the
 * gallery folders and other files to Download (`src-tauri/src/extras/
 * gallery.rs`, which also picks the folder). Apps stay with the installer.
 */

/** The paths of a drop that the installer does not take. */
export function nonApps(paths: readonly string[]): string[] {
  return paths.filter((path) => !looksInstallable(path));
}

/** What a drop of these paths copies, asked once per set of paths. */
export function useImportPlan(paths: readonly string[]): ImportPlan | null {
  const others = nonApps(paths);
  const key = others.join("\n");
  const [plan, setPlan] = useState<ImportPlan | null>(null);
  useEffect(() => {
    if (key.length === 0) {
      setPlan(null);
      return;
    }
    let live = true;
    void invoke<ImportPlan | null>("plan_media_import", {
      paths: key.split("\n"),
    })
      .then((next) => {
        if (live) setPlan(next ?? null);
      })
      .catch(() => {
        if (live) setPlan(null);
      });
    return () => {
      live = false;
    };
  }, [key]);
  return plan;
}

/** Copy the files to each device, then say what happened. */
export async function importToDevices(
  devices: readonly Device[],
  paths: readonly string[],
): Promise<void> {
  const others = nonApps(paths);
  if (others.length === 0 || devices.length === 0) return;
  let copied = 0;
  let media = 0;
  const failures: string[] = [];
  for (const device of devices) {
    try {
      const rows =
        (await invoke<Copied[] | null>("import_media", {
          id: device.id,
          paths: others,
        })) ?? [];
      for (const row of rows) {
        if (row.error) failures.push(`${device.display_name}: ${row.error}`);
        else {
          copied += 1;
          if (row.kind !== "other") media += 1;
        }
      }
    } catch (failure) {
      failures.push(`${device.display_name}: ${messageOf(failure)}`);
    }
  }
  const target =
    devices.length === 1
      ? devices[0].display_name
      : i18n.t("extras.gallery.devices", { count: devices.length });
  if (copied > 0) {
    showSuccessToast(
      media > 0
        ? i18n.t("extras.gallery.added", { count: copied, target })
        : i18n.t("extras.gallery.copied", { count: copied, target }),
    );
  }
  if (failures.length > 0) {
    showErrorToast(
      i18n.t("extras.gallery.failed", { count: failures.length }),
      failures.slice(0, 3).join("\n"),
    );
  }
}

/**
 * Files dropped on a device window: apps install on its device, other files
 * are copied to it. Only drops on this window count.
 */
export function useWindowDrop(device: Device | null) {
  const target = useRef(device);
  target.current = device;

  useEffect(() => {
    let live = true;
    const unlisten = getCurrentWebview().onDragDropEvent((event) => {
      if (!live) return;
      const payload = event.payload;
      if (payload.type !== "drop") return;
      const device = target.current;
      if (device?.status !== "running") {
        if (device) {
          showErrorToast(
            i18n.t("extras.gallery.notRunning", { name: device.display_name }),
          );
        }
        return;
      }
      void dropOn(device, payload.paths);
    });
    return () => {
      live = false;
      void unlisten.then((stop) => stop()).catch(() => {});
    };
  }, []);
}

async function dropOn(device: Device, paths: string[]) {
  const apps = paths.filter(looksInstallable);
  if (apps.length > 0) {
    try {
      const plan = await planSources(apps);
      const reports = await runInstallSets([device.id], plan.sets);
      const last = reports.at(-1);
      if (last && last.succeeded > 0) {
        showSuccessToast(
          i18n.t("extras.gallery.installed", { name: device.display_name }),
        );
      }
    } catch (failure) {
      showErrorToast(
        i18n.t("extras.gallery.installFailed", { name: device.display_name }),
        messageOf(failure),
      );
    }
  }
  await importToDevices([device], paths);
}
