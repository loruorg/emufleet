"use client";

import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { ExitFullScreen, FullScreen, Pin } from "@/components/icons";
import { RoundButton } from "@/components/phone/screen";
import { messageOf } from "@/hooks/use-fleet";
import { showErrorToast } from "@/lib/toast-utils";
import { cn } from "@/lib/utils";
import { windowKeyAction } from "@/lib/window-keys";
import type { WindowPrefs } from "@/types/device-window";

const DEFAULT: WindowPrefs = { pinned: false, fullScreen: false };

/**
 * Pin on top and full screen for this device window. The backend keeps both
 * per device and opens the window with them, so this reads what the window
 * has. F11 turns full screen on and off and Esc leaves it, before the device
 * gets the key. A window that the OS takes out of full screen (the green
 * button, a shortcut) is read again when its size changes.
 */
export function useWindowPrefs() {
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
      const action = windowKeyAction(event.key, current.current.fullScreen);
      if (!action) return;
      event.preventDefault();
      event.stopPropagation();
      void change({
        fullScreen:
          action === "toggleFullScreen" && !current.current.fullScreen,
      });
    };
    // Capture: the key must not reach the device screen first.
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [change]);

  return {
    prefs,
    setPinned: (pinned: boolean) => void change({ pinned }),
    setFullScreen: (fullScreen: boolean) => void change({ fullScreen }),
  };
}

/** The Pin and Full screen buttons of the window's top bar. */
export function WindowControls({
  prefs,
  onPin,
  onFullScreen,
}: {
  prefs: WindowPrefs;
  onPin: (pinned: boolean) => void;
  onFullScreen: (fullScreen: boolean) => void;
}) {
  const { t } = useTranslation();
  return (
    <>
      <RoundButton
        label={prefs.pinned ? t("deviceWindow.unpin") : t("deviceWindow.pin")}
        aria-pressed={prefs.pinned}
        onClick={() => onPin(!prefs.pinned)}
        className={cn(prefs.pinned && "bg-raised")}
      >
        <Pin className="size-5" weight={prefs.pinned ? 2.2 : 1.7} />
      </RoundButton>
      <RoundButton
        label={t("deviceWindow.fullScreen")}
        onClick={() => onFullScreen(true)}
      >
        <FullScreen className="size-5" />
      </RoundButton>
    </>
  );
}

/** The way out of full screen, in a corner over the black. */
export function LeaveFullScreen({ onLeave }: { onLeave: () => void }) {
  const { t } = useTranslation();
  return (
    <RoundButton
      label={t("deviceWindow.leaveFullScreen")}
      onClick={onLeave}
      className="absolute top-3 right-3 z-10 text-(--white) hover:bg-(--night-panel)"
    >
      <ExitFullScreen className="size-5" />
    </RoundButton>
  );
}
