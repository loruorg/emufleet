"use client";

import { invoke } from "@tauri-apps/api/core";

import { type DefaultBootMode, startHeadless } from "@/hooks/use-settings";

/**
 * Give a new device the "New devices boot" preference and start it, with the
 * emulator window only when the user asks for it. Setup and Create both end
 * here, so a first device is one action. A boot policy that cannot be written
 * does not stop the start: the device then boots cold, the default. Throws
 * only when the start fails.
 */
export async function bootNewDevice(
  id: string,
  bootPolicy: DefaultBootMode,
): Promise<void> {
  if (bootPolicy !== "coldBoot") {
    await invoke("set_boot_policy", {
      deviceId: id,
      policy: { mode: bootPolicy },
    }).catch(() => undefined);
  }
  await invoke("start_device", { id, headless: startHeadless() });
}
