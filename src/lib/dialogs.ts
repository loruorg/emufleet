"use client";

/** The file dialogs of this computer, and which files are Android apps. */

import { open } from "@tauri-apps/plugin-dialog";

const APP_KINDS = ["apk", "apks", "xapk", "apkm", "zip"];

/** True for a file that can be an Android app, by its name. */
export function looksInstallable(path: string): boolean {
  return APP_KINDS.some((kind) => path.toLowerCase().endsWith(`.${kind}`));
}

/** Ask for one or more APKs or bundles. Empty when the user cancels. */
export async function chooseApks(title: string): Promise<string[]> {
  const picked = await open({
    title,
    multiple: true,
    directory: false,
    filters: [{ name: "APK", extensions: APP_KINDS }],
  });
  return picked ?? [];
}

/** What a camera of a phone can show. */
const VIEW_KINDS = [
  ...["png", "jpg", "jpeg", "webp", "gif", "bmp"],
  ...["mp4", "m4v", "mov", "mkv", "webm", "3gp"],
];

/** Ask for a picture or a film. `null` when the user cancels. */
export async function chooseView(
  title: string,
  kinds: string,
): Promise<string | null> {
  return open({
    title,
    multiple: false,
    directory: false,
    filters: [{ name: kinds, extensions: VIEW_KINDS }],
  });
}

/** Ask for one host file or folder. `null` when the user cancels. */
export async function chooseHostPath(
  title: string,
  directory: boolean,
): Promise<string | null> {
  return open({ title, multiple: false, directory });
}
