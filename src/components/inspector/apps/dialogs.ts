"use client";

/**
 * Native file dialogs for the apps, files and log surfaces.
 *
 * A typed absolute path was the only way in before. The save dialog asks the
 * operating system's own "replace?" question, so a path from it is already
 * confirmed for an overwrite.
 */

import { open, save } from "@tauri-apps/plugin-dialog";

const APK_FILTER = {
  name: "APK",
  extensions: ["apk", "apks", "xapk", "apkm", "zip"],
};

/** Ask for one or more APKs or bundles. Empty when the user cancels. */
export async function chooseApks(title: string): Promise<string[]> {
  const picked = await open({
    title,
    multiple: true,
    directory: false,
    filters: [APK_FILTER],
  });
  if (picked === null) return [];
  return Array.isArray(picked) ? picked : [picked];
}

/** Ask for one host file or folder. `null` when the user cancels. */
export async function chooseHostPath(
  title: string,
  directory: boolean,
): Promise<string | null> {
  const picked = await open({ title, multiple: false, directory });
  return typeof picked === "string" ? picked : null;
}

/** Ask where to save a file. `null` when the user cancels. */
export async function chooseSavePath(
  title: string,
  defaultPath: string,
  extension?: string,
): Promise<string | null> {
  return save({
    title,
    defaultPath,
    filters: extension
      ? [{ name: extension.toUpperCase(), extensions: [extension] }]
      : undefined,
  });
}

/** A file-name-safe stamp of now, such as `2026-11-15-10-02-11`. */
export function fileStamp(date = new Date()): string {
  const pad = (value: number) => String(value).padStart(2, "0");
  return [
    date.getFullYear(),
    pad(date.getMonth() + 1),
    pad(date.getDate()),
    pad(date.getHours()),
    pad(date.getMinutes()),
    pad(date.getSeconds()),
  ].join("-");
}

/** A device name as part of a file name. */
export function fileSafe(name: string): string {
  return (
    name.replace(/[^A-Za-z0-9_-]+/g, "-").replace(/^-+|-+$/g, "") || "device"
  );
}
