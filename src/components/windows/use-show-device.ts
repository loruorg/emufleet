"use client";

import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { useEffect } from "react";

import { openEditor } from "@/components/keymap/store";
import { useShell } from "@/components/shell/shell-context";
import type { ShowDevice } from "@/types/device-window";

/** Sent by the backend when a device window asks for all controls. */
const SHOW_EVENT = "show-device";

/** In the main window: show the device that a device window asks for. */
export function useShowDevice() {
  const { openDevice } = useShell();
  useEffect(() => {
    const unlisten = getCurrentWebviewWindow().listen<ShowDevice>(
      SHOW_EVENT,
      ({ payload }) => {
        openDevice(payload.id);
        if (payload.edit) openEditor(payload.id);
      },
    );
    return () => {
      void unlisten.then((stop) => stop()).catch(() => {});
    };
  }, [openDevice]);
}
