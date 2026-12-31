"use client";

import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import {
  type RefObject,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";

import { messageOf } from "@/hooks/use-fleet";
import { isMacPlatform } from "@/lib/format";
import { showErrorToast } from "@/lib/toast-utils";
import { windowKeyAction } from "@/lib/window-keys";
import type { WindowPrefs } from "@/types/device-window";

const DEFAULT: WindowPrefs = { pinned: false, fullScreen: false };

/**
 * Pin on top and full screen for this device window. The backend keeps both
 * per device and opens the window with them, so this reads what the window
 * has. F11 turns full screen on and off and Esc leaves it, before the device
 * gets the key. A window that the OS takes out of full screen (a shortcut)
 * is read again when its size changes.
 *
 * A window without a title bar has no close button for the system, so ⌘W and
 * ⌘M are handled here too. While `menu` is true, Esc belongs to the menu.
 */
export function useWindowPrefs(menu: RefObject<boolean>) {
  const { t } = useTranslation();
  const [prefs, setPrefs] = useState<WindowPrefs>(DEFAULT);
  const current = useRef(prefs);
  current.current = prefs;

  useEffect(() => {
    let live = true;
    void invoke<WindowPrefs | null>("device_window_prefs")
      .then((read) => {
        if (live && read) setPrefs(read);
      })
      .catch(() => {});
    let timer = 0;
    const unlisten = getCurrentWebviewWindow().onResized(() => {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        void invoke<WindowPrefs | null>("sync_device_window_prefs")
          .then((read) => {
            if (live && read) setPrefs(read);
          })
          .catch(() => {});
      }, 300);
    });
    return () => {
      live = false;
      window.clearTimeout(timer);
      void unlisten.then((stop) => stop()).catch(() => {});
    };
  }, []);

  const change = useCallback(
    async (patch: Partial<WindowPrefs>) => {
      const next = { ...current.current, ...patch };
      setPrefs(next);
      try {
        const saved = await invoke<WindowPrefs | null>(
          "set_device_window_prefs",
          { prefs: next },
        );
        if (saved) setPrefs(saved);
      } catch (failure) {
        setPrefs(current.current);
        showErrorToast(t("deviceWindow.prefsFailed"), messageOf(failure));
      }
    },
    [t],
  );

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const { fullScreen } = current.current;
      const action = windowKeyAction(event, fullScreen, isMacPlatform());
      if (!action || (action === "leaveFullScreen" && menu.current)) return;
      event.preventDefault();
      event.stopPropagation();
      if (action === "close") void getCurrentWebviewWindow().close();
      else if (action === "minimize") void getCurrentWebviewWindow().minimize();
      else {
        void change({
          fullScreen: action === "toggleFullScreen" && !fullScreen,
        });
      }
    };
    // Capture: the key must not reach the device screen first.
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [change, menu]);

  return {
    prefs,
    setPinned: (pinned: boolean) => void change({ pinned }),
    setFullScreen: (fullScreen: boolean) => void change({ fullScreen }),
  };
}
