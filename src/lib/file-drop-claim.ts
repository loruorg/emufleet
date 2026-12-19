"use client";

import { listen, TauriEvent, type UnlistenFn } from "@tauri-apps/api/event";
import { useEffect, useRef } from "react";

/**
 * Files dropped on the window arrive as Tauri events, never as DOM drop
 * events. A screen that takes dropped files for itself claims them while it
 * is open, and the window-wide APK drop ignores the drags.
 */

let claims = 0;

/** True while a screen takes dropped files for itself. */
export function isFileDropClaimed(): boolean {
  return claims > 0;
}

interface DragPayload {
  paths?: string[];
}

export interface FileDropHandlers {
  /** Files are over the window, or left it (`false`). */
  onOver: (over: boolean) => void;
  onDrop: (paths: string[]) => void;
}

/** Take the files dropped on the window while `active`. */
export function useFileDropClaim(active: boolean, handlers: FileDropHandlers) {
  const current = useRef(handlers);
  current.current = handlers;
  useEffect(() => {
    if (!active) return;
    claims += 1;
    const handles: Promise<UnlistenFn>[] = [
      listen<DragPayload>(TauriEvent.DRAG_ENTER, () =>
        current.current.onOver(true),
      ),
      listen<DragPayload>(TauriEvent.DRAG_OVER, () =>
        current.current.onOver(true),
      ),
      listen<DragPayload>(TauriEvent.DRAG_LEAVE, () =>
        current.current.onOver(false),
      ),
      listen<DragPayload>(TauriEvent.DRAG_DROP, (event) => {
        current.current.onOver(false);
        const paths = event.payload?.paths ?? [];
        if (paths.length > 0) current.current.onDrop(paths);
      }),
    ];
    return () => {
      claims -= 1;
      for (const handle of handles) {
        void handle.then((off) => off()).catch(() => {});
      }
    };
  }, [active]);
}
