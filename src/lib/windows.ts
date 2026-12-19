import { invoke } from "@tauri-apps/api/core";

import i18n from "@/i18n";
import { showErrorToast } from "@/lib/toast-utils";

/**
 * Open a device in its own window, or bring that window to the front. With
 * `start`, a stopped device starts there, with the start settings of this app.
 */
export async function openDeviceWindow(
  id: string,
  start: boolean,
): Promise<void> {
  try {
    await invoke("open_device_window", { id, start });
  } catch (error) {
    showErrorToast(i18n.t("windows.openFailed"), String(error));
  }
}

/** Open the fleet wall in its own window, or bring it to the front. */
export async function openFleetWindow(): Promise<void> {
  try {
    await invoke("open_fleet_window");
  } catch (error) {
    showErrorToast(i18n.t("windows.openFailed"), String(error));
  }
}
