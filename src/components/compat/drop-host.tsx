"use client";

import { listen, TauriEvent } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";

import { addFiles, changeOptions, refusal } from "@/components/compat/actions";
import { EmptyIcon } from "@/components/compat/app-icon";
import { APP_SCREEN } from "@/components/compat/app-screen";
import {
  setFolderTarget,
  useFolderTarget,
} from "@/components/compat/drop-store";
import { Plus } from "@/components/icons";
import { looksInstallable } from "@/components/inspector/apps/install-store";
import { useShell } from "@/components/shell/shell-context";
import { readCompatApps, useCompatApp } from "@/hooks/use-compat";
import { dropOwner } from "@/lib/drop-owner";
import {
  dropPoint,
  droppedFolder,
  isFileDropClaimed,
} from "@/lib/file-drop-claim";
import { showErrorToast } from "@/lib/toast-utils";

interface DragPayload {
  paths?: string[];
  position?: { x: number; y: number };
}

/** What hangs over the window. A folder is known a moment after it enters. */
type Drag =
  | { kind: "apps"; count: number }
  | { kind: "folder"; path: string }
  | { kind: "other"; paths: string[] };

/**
 * Files dropped on the main window. An app is added, on every tab. A folder
 * goes to the app whose icon is under it, or to the app whose details are
 * open. An open emulator and a screen that wants files keep their own drops.
 */
export function CompatDropHost() {
  const { tab, stack, selectedIds, setPane } = useShell();
  const [drag, setDrag] = useState<Drag | null>(null);
  const top = stack.at(-1);
  const detailsOf =
    tab === "apps" && top?.screen === APP_SCREEN
      ? (top.params.id ?? null)
      : null;
  const mine = dropOwner(tab, stack, selectedIds.length) === "apps";

  const latest = useRef({ mine, detailsOf, setPane });
  latest.current = { mine, detailsOf, setPane };

  useEffect(() => {
    const target = getCurrentWebview().label;
    let live = true;
    let current: Drag | null = null;
    let serial = 0;

    const show = (next: Drag | null) => {
      current = next;
      const visible = latest.current.mine && !isFileDropClaimed();
      setDrag(visible ? next : null);
    };
    const appAt = (position: DragPayload["position"]): string | null => {
      if (latest.current.detailsOf) return latest.current.detailsOf;
      if (!position) return null;
      const { x, y } = dropPoint(position);
      return (
        document
          .elementFromPoint(x, y)
          ?.closest<HTMLElement>("[data-app-id]")
          ?.getAttribute("data-app-id") ?? null
      );
    };
    const aim = (position: DragPayload["position"]) => {
      const folder = current?.kind === "folder";
      const free = latest.current.mine && !isFileDropClaimed();
      setFolderTarget(folder && free ? appAt(position) : null);
    };
    const end = () => {
      serial += 1;
      current = null;
      setDrag(null);
      setFolderTarget(null);
    };

    const enter = ({ paths = [], position }: DragPayload) => {
      serial += 1;
      const mineNow = serial;
      const apps = paths.filter(looksInstallable).length;
      if (apps > 0) {
        show({ kind: "apps", count: apps });
        return;
      }
      void droppedFolder(paths)
        .catch(() => null)
        .then((path) => {
          if (!live || mineNow !== serial) return;
          show(path ? { kind: "folder", path } : { kind: "other", paths });
          aim(position);
        });
    };

    const drop = async ({ paths = [], position }: DragPayload) => {
      const { mine: owned, setPane: go } = latest.current;
      const taken = !owned || isFileDropClaimed();
      const known = current;
      const id = appAt(position);
      end();
      if (taken || paths.length === 0) return;
      if (paths.some(looksInstallable)) {
        go("apps");
        await addFiles(paths);
        return;
      }
      const folder =
        known?.kind === "folder"
          ? known.path
          : await droppedFolder(paths).catch(() => null);
      if (!folder) {
        showErrorToast(refusal(paths));
        return;
      }
      const app = readCompatApps().find((entry) => entry.id === id);
      if (app) await changeOptions(app, { folder });
    };

    const on = (event: TauriEvent, handler: (payload: DragPayload) => void) =>
      listen<DragPayload>(
        event,
        ({ payload }) => {
          if (live) handler(payload ?? {});
        },
        { target },
      );
    const handles = [
      on(TauriEvent.DRAG_ENTER, enter),
      on(TauriEvent.DRAG_OVER, ({ position }) => {
        show(current);
        aim(position);
      }),
      on(TauriEvent.DRAG_LEAVE, end),
      on(TauriEvent.DRAG_DROP, (payload) => void drop(payload)),
    ];
    return () => {
      live = false;
      setFolderTarget(null);
      for (const handle of handles) {
        void handle.then((off) => off()).catch(() => {});
      }
    };
  }, []);

  return drag && typeof document !== "undefined"
    ? createPortal(<DropOverlay drag={drag} />, document.body)
    : null;
}

function DropOverlay({ drag }: { drag: Drag }) {
  const { t } = useTranslation();
  const app = useCompatApp(useFolderTarget());

  if (drag.kind === "apps") {
    return (
      <div className="drop-scrim pointer-events-none fixed inset-0 z-[80] grid place-items-center p-6">
        <div className="drop-card bg-float text-ink lip cast flex w-full max-w-[17rem] flex-col items-center rounded-(--radius-card) px-6 py-9 text-center">
          <EmptyIcon className="size-22">
            <Plus className="text-ink size-8" />
          </EmptyIcon>
          <p className="font-display mt-5 text-[1.375rem] leading-7 uppercase">
            {t("compat.drop.add", { count: drag.count })}
          </p>
        </div>
      </div>
    );
  }
  return (
    <p
      className="drop-card bg-float text-ink lip cast pointer-events-none fixed inset-x-3 z-[80] mx-auto w-fit max-w-[calc(100vw-1.5rem)] rounded-xl px-5 py-3 text-center text-sm font-medium wrap-anywhere text-balance"
      style={{ bottom: "calc(var(--bar-bottom) + 0.75rem)" }}
    >
      {drag.kind === "other"
        ? refusal(drag.paths)
        : app
          ? t("compat.drop.folder", { name: app.name })
          : t("compat.drop.folderHint")}
    </p>
  );
}
