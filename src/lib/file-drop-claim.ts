"use client";

import { invoke } from "@tauri-apps/api/core";
import { listen, TauriEvent, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { type RefObject, useEffect, useRef } from "react";

/**
 * Files dropped on the window arrive as Tauri events, never as DOM drop
 * events. A screen that takes dropped files for itself claims them while it
 * is open, and the window-wide APK drop ignores the drags.
 */

let claims = 0;
/** Drags that a single row holds, which come before a whole screen's claim. */
let held = 0;

/** True while a screen takes dropped files for itself. */
export function isFileDropClaimed(): boolean {
  return claims > 0 || held > 0;
}

interface DragPayload {
  paths?: string[];
  /** From the corner of the webview. Read it with `dropPoint`. */
  position?: DropPosition;
}

interface DropPosition {
  x: number;
  y: number;
}

/**
 * Where a drag is, in CSS pixels. The event calls every position physical, but
 * only Windows sends physical pixels: macOS and GTK send logical ones.
 */
export function dropPoint({ x, y }: DropPosition): DropPosition {
  const scale = /Windows/.test(navigator.userAgent)
    ? window.devicePixelRatio
    : 1;
  return { x: x / scale, y: y / scale };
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
        current.current.onOver(held === 0),
      ),
      listen<DragPayload>(TauriEvent.DRAG_OVER, () =>
        current.current.onOver(held === 0),
      ),
      listen<DragPayload>(TauriEvent.DRAG_LEAVE, () =>
        current.current.onOver(false),
      ),
      listen<DragPayload>(TauriEvent.DRAG_DROP, (event) => {
        current.current.onOver(false);
        const paths = event.payload?.paths ?? [];
        if (held === 0 && paths.length > 0) current.current.onDrop(paths);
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

/** The one folder a drop is made of, or null when it is anything else. */
export async function droppedFolder(
  paths: readonly string[],
): Promise<string | null> {
  if (paths.length !== 1) return null;
  return invoke<string | null>("dropped_folder", { path: paths[0] });
}

/**
 * Take one folder dropped on an element of this window. The drag is held only
 * while it is over the element, so the rest of the window keeps its own drop.
 */
export function useFolderDrop(
  target: RefObject<HTMLElement | null>,
  active: boolean,
  handlers: { onOver: (over: boolean) => void; onDrop: (path: string) => void },
) {
  const current = useRef(handlers);
  current.current = handlers;
  useEffect(() => {
    if (!active) return;
    const { label } = getCurrentWebview();
    let live = true;
    let holding = false;
    let folder: string | null = null;
    let drag = 0;

    const hold = (next: boolean) => {
      if (next === holding) return;
      holding = next;
      held += next ? 1 : -1;
      current.current.onOver(next);
    };
    const move = (position: DropPosition | undefined) => {
      const box = target.current?.getBoundingClientRect();
      if (!box || !position || folder === null) return hold(false);
      const { x, y } = dropPoint(position);
      hold(x >= box.left && x <= box.right && y >= box.top && y <= box.bottom);
    };

    const on = (event: TauriEvent, handler: (payload: DragPayload) => void) =>
      listen<DragPayload>(
        event,
        ({ payload }) => {
          if (live) handler(payload ?? {});
        },
        { target: label },
      );

    const handles: Promise<UnlistenFn>[] = [
      on(TauriEvent.DRAG_ENTER, ({ paths, position }) => {
        folder = null;
        drag += 1;
        const mine = drag;
        void droppedFolder(paths ?? [])
          .then((path) => {
            if (!live || mine !== drag) return;
            folder = path;
            move(position);
          })
          .catch(() => {});
      }),
      on(TauriEvent.DRAG_OVER, ({ position }) => move(position)),
      on(TauriEvent.DRAG_LEAVE, () => {
        drag += 1;
        folder = null;
        hold(false);
      }),
      on(TauriEvent.DRAG_DROP, ({ position }) => {
        move(position);
        const path = holding ? folder : null;
        drag += 1;
        folder = null;
        // The other listeners of this drop must still find it held.
        window.setTimeout(() => hold(false), 0);
        if (path !== null) current.current.onDrop(path);
      }),
    ];
    return () => {
      live = false;
      hold(false);
      for (const handle of handles) {
        void handle.then((off) => off()).catch(() => {});
      }
    };
  }, [active, target]);
}
