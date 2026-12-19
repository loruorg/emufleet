"use client";

import { open, save } from "@tauri-apps/plugin-dialog";
import type { TFunction } from "i18next";

import { freeName } from "@/components/macros/model";
import {
  exportMacro,
  importMacro,
  playMacro,
  readMacros,
  startRecording,
  stopRecording,
} from "@/components/macros/store";
import { messageOf } from "@/hooks/use-fleet";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import type { Macro } from "@/types/macros";

/**
 * The macro actions more than one control runs: the section, the device
 * screen, the palette, the shortcuts and the device window.
 */

export function beginRecording(deviceId: string, t: TFunction) {
  return startRecording(deviceId, t("macros.errors.record"));
}

/** Stop a recording and save it under a free name. */
export async function saveRecording(
  deviceId: string,
  t: TFunction,
): Promise<Macro | null> {
  const name = freeName(
    t("macros.record.baseName"),
    readMacros().macros.map((item) => item.name),
  );
  const saved = await stopRecording(deviceId, name, t("macros.errors.save"));
  if (saved) {
    showSuccessToast(
      t("macros.record.saved", { name: saved.name }),
      t("macros.record.savedSteps", { count: saved.steps.length }),
    );
  }
  return saved;
}

/** Play a macro on devices with the options last used. */
export function playOn(macro: Macro, deviceIds: string[], t: TFunction) {
  return playMacro(
    macro.id,
    { kind: "devices", deviceIds },
    readMacros().options,
    t("macros.errors.play"),
  );
}

const FILTERS = (t: TFunction) => [
  { name: t("macros.files"), extensions: ["json"] },
];

export async function importFromFile(t: TFunction): Promise<Macro | null> {
  let path: string | string[] | null;
  try {
    path = await open({
      title: t("macros.import"),
      multiple: false,
      directory: false,
      filters: FILTERS(t),
    });
  } catch (error) {
    showErrorToast(t("macros.errors.import"), messageOf(error));
    return null;
  }
  if (typeof path !== "string") return null;
  const added = await importMacro(path, t("macros.errors.import"));
  if (added) showSuccessToast(t("macros.imported", { name: added.name }));
  return added;
}

export async function exportToFile(macro: Macro, t: TFunction) {
  let path: string | null;
  try {
    path = await save({
      title: t("macros.export"),
      defaultPath: `${macro.name.replace(/[\\/:*?"<>|]+/g, "-")}.json`,
      filters: FILTERS(t),
    });
  } catch (error) {
    showErrorToast(t("macros.errors.export"), messageOf(error));
    return;
  }
  if (!path) return;
  if (await exportMacro(macro.id, path, t("macros.errors.export"))) {
    showSuccessToast(t("macros.exported", { name: macro.name }));
  }
}
