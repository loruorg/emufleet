"use client";

import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

/**
 * Ask for a system image zip and install it. Resolves to the package path,
 * or null when the user closed the dialog. Progress reports on the same event
 * as a download, so the downloads list shows it.
 */
export async function installLocalImage(
  sdkPath: string,
  title: string,
): Promise<string | null> {
  const path = await open({
    title,
    multiple: false,
    directory: false,
    filters: [{ name: "Zip", extensions: ["zip"] }],
  });
  if (typeof path !== "string") return null;
  return invoke<string>("install_local_image_cmd", { sdkPath, path });
}
