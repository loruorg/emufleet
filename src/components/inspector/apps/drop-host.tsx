"use client";

/**
 * Drag an APK onto the window.
 *
 * A drop does not go to "the device", it goes to THE SELECTION. Drop a build
 * with twelve devices selected and twelve devices get it, from one gesture,
 * with one host-side unpack shared between them.
 *
 * The target is discoverable without a dashed box sitting in the layout for
 * ever. Three things make it so, and none of them costs a pixel at rest:
 *
 * 1. The overlay exists only while something is actually over the window, and
 *    it names the exact devices before the pointer is released.
 * 2. The status bar carries a ring for as long as a run is going.
 * 3. The Apps section draws the tray and says it in its caption.
 *
 * This component is mounted as a status-bar item, which is how it reaches the
 * shell's selection without any shell file being edited. Its two floating
 * layers are portalled to `document.body`, so nothing invalid is nested inside
 * the status bar.
 */

import {
  type EventCallback,
  listen,
  TauriEvent,
  type UnlistenFn,
} from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import type { TFunction } from "i18next";
import {
  type CSSProperties,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";

import {
  folderToDevices,
  importToDevices,
  nonApps,
  useDroppedFolder,
  useImportPlan,
} from "@/components/extras/media-drop";
import { Close } from "@/components/icons";
import { InstallMonitor } from "@/components/inspector/apps/install-panel";
import {
  baseName,
  installTargets,
  looksInstallable,
  planSources,
  resetInstall,
  runInstallSets,
  useInstall,
} from "@/components/inspector/apps/install-store";
import { Announce } from "@/components/inspector/apps/parts";
import { Ring } from "@/components/inspector/kit";
import { RoundButton } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import { useDevices } from "@/hooks/use-devices";
import { dropOwner } from "@/lib/drop-owner";
import { droppedFolder, isFileDropClaimed } from "@/lib/file-drop-claim";
import type { SourcePlan } from "@/types/apps";
import type { Device } from "@/types/device";

interface DragPayload {
  paths?: string[];
  position?: { x: number; y: number };
}

/**
 * Drops on this window and on the fleet window, which act on the same
 * selection. A device window takes the drops on it for its own device.
 * `owns` says whether a drop on this window is for the emulators now.
 */
function listenDrops(
  event: TauriEvent,
  owns: () => boolean,
  handler: EventCallback<DragPayload>,
): Promise<UnlistenFn> {
  return Promise.all([
    listen<DragPayload>(
      event,
      (payload) => {
        if (owns()) handler(payload);
      },
      { target: getCurrentWebview().label },
    ),
    listen<DragPayload>(event, handler, { target: "fleet" }),
  ]).then((offs) => () => {
    for (const off of offs) off();
  });
}

export function DropHost() {
  const { t } = useTranslation();
  const { selectedIds, tab, stack } = useShell();
  const devices = useDevices();
  const install = useInstall();
  const [paths, setPaths] = useState<string[]>([]);
  const [dragging, setDragging] = useState(false);
  const [announcement, setAnnouncement] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [mounted, setMounted] = useState(false);

  useEffect(() => setMounted(true), []);

  const targets = useMemo(
    () => installTargets(devices, selectedIds),
    [devices, selectedIds],
  );

  // A folder belongs to the emulator on the screen, whether it runs or not.
  const opened = stack.findLast((route) => openDevice(route) !== null);
  const openId = opened ? openDevice(opened) : null;
  const folderTargets = useMemo(() => {
    const open = devices.filter((device) => device.id === openId);
    if (open.length > 0) return open;
    const selected = devices.filter((device) =>
      selectedIds.includes(device.id),
    );
    if (selected.length > 0) return selected;
    return targets.length === 1 ? targets : [];
  }, [devices, openId, selectedIds, targets]);

  const drop = useCallback(
    async (
      dropped: string[],
      targetDevices: Device[],
      folderDevices: Device[],
    ) => {
      const folder = await droppedFolder(dropped).catch(() => null);
      if (folder !== null) {
        if (folderDevices.length > 0)
          await folderToDevices(folderDevices, folder);
        return;
      }
      if (targetDevices.length === 0) return;
      // Photos, videos and other files are copied to the devices; apps install.
      void importToDevices(targetDevices, dropped);
      const apps = dropped.filter(looksInstallable);
      if (apps.length === 0) return;
      const ids = targetDevices.map((device) => device.id);
      let plan: SourcePlan;
      try {
        plan = await planSources(apps);
      } catch (error) {
        setNotice(String(error));
        return;
      }
      setNotice(
        plan.ignored.length > 0
          ? t("inspectorApps.drop.ignored", {
              count: plan.ignored.length,
              names: plan.ignored.map(baseName).join(", "),
            })
          : null,
      );
      if (plan.sets.length === 0) return;
      setAnnouncement(
        t("inspectorApps.announce.installStarted", {
          file: plan.sets.map((set) => baseName(set.paths[0] ?? "")).join(", "),
          count: ids.length,
        }),
      );
      const reports = await runInstallSets(ids, plan.sets);
      const last = reports[reports.length - 1];
      if (last) {
        setAnnouncement(
          t("inspectorApps.announce.installDone", {
            succeeded: last.succeeded,
            total: last.total,
          }),
        );
      }
    },
    [t],
  );

  // The listeners are registered once. The drop reads the targets and the
  // handler from refs, so a status event every few seconds, which makes new
  // `devices`, does not register them again.
  const owned = dropOwner(tab, stack, selectedIds.length) === "devices";
  const latest = useRef({ drop, targets, folderTargets, owned });
  latest.current = { drop, targets, folderTargets, owned };

  useEffect(() => {
    let live = true;
    const owns = () => latest.current.owned;
    const handles: Promise<UnlistenFn>[] = [
      listenDrops(TauriEvent.DRAG_ENTER, owns, (event) => {
        if (!live) return;
        setDragging(!isFileDropClaimed());
        if (event.payload?.paths?.length) setPaths(event.payload.paths);
      }),
      listenDrops(TauriEvent.DRAG_OVER, owns, (event) => {
        if (!live) return;
        setDragging(!isFileDropClaimed());
        if (event.payload?.paths?.length) setPaths(event.payload.paths);
      }),
      listenDrops(TauriEvent.DRAG_LEAVE, owns, () => {
        if (!live) return;
        setDragging(false);
        setPaths([]);
      }),
      listenDrops(TauriEvent.DRAG_DROP, owns, (event) => {
        if (!live || isFileDropClaimed()) return;
        setDragging(false);
        const dropped = event.payload?.paths ?? [];
        setPaths([]);
        const now = latest.current;
        void now.drop(dropped, now.targets, now.folderTargets);
      }),
    ];
    return () => {
      live = false;
      for (const handle of handles) void handle.then((off) => off());
    };
  }, []);

  const total = install.report?.total ?? install.targets.length;
  const finished = install.report
    ? install.report.total
    : Object.values(install.progress).filter(
        (entry) => entry.phase === "done" || entry.phase === "failed",
      ).length;
  const label = t("inspectorApps.install.statusLabel", {
    file: baseName(install.path),
    done: finished,
    total,
  });

  return (
    <>
      <Announce message={announcement} />

      {install.running || install.report ? (
        <span title={label} className="grid size-8 place-items-center">
          <Ring
            value={
              install.running && finished === 0
                ? null
                : finished / Math.max(total, 1)
            }
            size={26}
            label={label}
          >
            {total > 1 ? finished : null}
          </Ring>
        </span>
      ) : null}

      {mounted
        ? createPortal(
            <>
              {dragging ? (
                <DragOverlay
                  paths={paths}
                  targets={targets}
                  folderTargets={folderTargets}
                  t={t}
                />
              ) : null}
              <InstallSheet
                devices={devices}
                t={t}
                onClose={() => {
                  setNotice(null);
                  resetInstall();
                }}
                install={install}
                notice={notice}
              />
            </>,
            document.body,
          )
        : null}
    </>
  );
}

/** The emulator that a screen is about. */
function openDevice(route: {
  screen: string;
  params: Record<string, string | undefined>;
}): string | null {
  if (route.screen === "device") return route.params.id ?? null;
  if (route.screen === "section") return route.params.device ?? null;
  return null;
}

/* -------------------------------------------------------------------------
 * The overlay
 * ---------------------------------------------------------------------- */

function DragOverlay({
  paths,
  targets: running,
  folderTargets,
  t,
}: {
  paths: string[];
  targets: Device[];
  folderTargets: Device[];
  t: TFunction;
}) {
  const folder = useDroppedFolder(paths);
  const targets = folder ? folderTargets : running;
  const apk = paths.find(looksInstallable);
  const installable = paths.filter(looksInstallable).length;
  const first = paths[0];
  // Files that are not apps are copied: photos and videos to the gallery,
  // the rest to Download. One folder becomes the emulator's folder.
  const others = nonApps(paths);
  const copy = useImportPlan(paths);
  const copied = copy?.items.length ?? others.length;
  const media = copy?.items.filter((item) => item.kind !== "other").length ?? 0;
  const wrongFile =
    folder === null &&
    first !== undefined &&
    apk === undefined &&
    copy !== null &&
    copied === 0;
  const noTarget =
    (apk !== undefined || others.length > 0) && targets.length === 0;
  const refused = wrongFile || noTarget;

  const names = targets.slice(0, 3).map((device) => device.display_name);
  const more = targets.length - names.length;

  return (
    <div className="apps-overlay pointer-events-none fixed inset-0 z-[80] flex items-center justify-center p-6">
      <div className="apps-drop-card bg-float text-ink relative flex w-full max-w-[22rem] flex-col items-center gap-4 rounded-[var(--radius-card)] px-6 py-7 text-center shadow-[0_24px_48px_-24px_rgba(0,0,0,0.5)]">
        <DropTarget refused={refused} />

        <div className="flex min-w-0 flex-col items-center gap-1">
          <p
            className="font-data text-ink max-w-full truncate text-sm"
            title={paths.join("\n")}
          >
            {installable > 1
              ? t("inspectorApps.drop.files", { count: installable })
              : apk
                ? baseName(apk)
                : first
                  ? baseName(first)
                  : t("inspectorApps.install.title")}
          </p>

          {wrongFile ? (
            <Refusal
              title={t("extras.gallery.skipped", {
                count: copy?.skipped.length ?? 1,
              })}
              body={t("extras.gallery.foldersHint")}
            />
          ) : noTarget ? (
            <Refusal
              title={t("inspectorApps.drop.noTarget")}
              body={t("inspectorApps.drop.noTargetHint")}
            />
          ) : (
            <>
              <p className="text-ink text-lg font-medium">
                {folder
                  ? targets.length === 1
                    ? t("folder.dropOne", { name: targets[0].display_name })
                    : t("folder.dropMany", { count: targets.length })
                  : apk
                    ? targets.length === 1
                      ? t("inspectorApps.drop.titleOne", {
                          name: targets[0].display_name,
                        })
                      : t("inspectorApps.drop.titleMany", {
                          count: targets.length,
                        })
                    : targets.length === 1
                      ? t("extras.gallery.titleOne", {
                          name: targets[0].display_name,
                        })
                      : t("extras.gallery.titleMany", {
                          count: targets.length,
                        })}
              </p>
              {copied > 0 && folder === null ? (
                <p className="text-muted text-sm text-pretty">
                  {media > 0
                    ? t("extras.gallery.dropMedia", { count: media })
                    : t("extras.gallery.dropFiles", { count: copied })}
                  {" · "}
                  {t("extras.gallery.where")}
                </p>
              ) : null}
              {targets.length > 1 ? (
                <p
                  className="text-muted max-w-full truncate text-sm"
                  title={targets
                    .map((device) => device.display_name)
                    .join(", ")}
                >
                  {names.join(" · ")}
                  {more > 0
                    ? ` · ${t("inspectorApps.drop.andMore", { count: more })}`
                    : ""}
                </p>
              ) : null}
            </>
          )}
        </div>
      </div>
    </div>
  );
}

/**
 * The drop target in line art: a tray and the arrow into it, drawn in while a
 * file is over the window. A refused drop strikes the tray instead.
 */
function DropTarget({ refused }: { refused: boolean }) {
  return (
    <svg
      viewBox="0 0 120 88"
      className="text-ink h-[88px] w-[120px]"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path
        d="M8 52v20a8 8 0 0 0 8 8h88a8 8 0 0 0 8-8V52"
        className="draw-line"
        style={{ "--len": 150 } as CSSProperties}
      />
      <path
        d="M8 52h26l7 10h38l7-10h26"
        className="draw-line"
        style={{ "--len": 130 } as CSSProperties}
      />
      {refused ? (
        <path
          d="M30 20 90 74"
          className="draw-line"
          style={{ "--len": 82 } as CSSProperties}
        />
      ) : (
        <path
          d="M60 6v40M48 34l12 12 12-12"
          className="draw-line apps-drop-arrow"
          style={{ "--len": 76 } as CSSProperties}
        />
      )}
    </svg>
  );
}

function Refusal({ title, body }: { title: string; body: string }) {
  return (
    <>
      <p className="text-ink text-lg font-medium">{title}</p>
      <p className="text-muted text-sm text-pretty">{body}</p>
    </>
  );
}

/* -------------------------------------------------------------------------
 * The run readout
 * ---------------------------------------------------------------------- */

/**
 * The one place an install run reports itself.
 *
 * It floats above the tab bar rather than living in a section, because a
 * fleet install is not scoped to one device — it is a fleet event, and the
 * user goes on working while it runs.
 */
function InstallSheet({
  install,
  devices,
  onClose,
  notice,
  t,
}: {
  install: ReturnType<typeof useInstall>;
  devices: Device[];
  onClose: () => void;
  /** Files of the drop that were not installed, and why. */
  notice: string | null;
  t: TFunction;
}) {
  const showing =
    install.running ||
    install.report !== null ||
    install.error !== null ||
    notice !== null;
  if (!showing) return null;
  const name =
    install.parts.length > 0
      ? t("inspectorApps.install.withParts", {
          file: baseName(install.path),
          count: install.parts.length,
        })
      : baseName(install.path);

  return (
    <aside
      aria-label={t("inspectorApps.install.title")}
      data-slot="install-sheet"
      className="apps-sheet bg-float fixed inset-x-3 z-[70] mx-auto flex max-h-[46vh] max-w-[31rem] flex-col rounded-[var(--radius-card)] shadow-[0_18px_40px_-18px_rgba(0,0,0,0.55)]"
      style={{ bottom: "calc(var(--bar-bottom) + 0.75rem)" }}
    >
      <header className="flex items-center gap-2 py-1.5 pr-1.5 pl-5">
        <span
          className="font-data text-ink min-w-0 flex-1 truncate text-sm"
          title={[install.path, ...install.parts].join("\n")}
        >
          {name}
        </span>
        <RoundButton
          label={t("inspectorApps.state.close")}
          onClick={onClose}
          className="size-11"
        >
          <Close className="size-5" />
        </RoundButton>
      </header>

      <div className="min-h-0 flex-1 overflow-y-auto px-5 pb-4">
        {notice ? (
          <p className="text-muted pb-3 text-xs text-pretty">{notice}</p>
        ) : null}
        <InstallMonitor
          devices={devices}
          targets={install.targets}
          progress={install.progress}
          report={install.report}
          running={install.running}
          error={install.error}
          t={t}
        />
      </div>
    </aside>
  );
}
