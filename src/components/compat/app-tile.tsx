"use client";

import { memo, type PointerEvent, useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";

import {
  AppIcon,
  BusyRing,
  EmptyIcon,
  ProgressRing,
} from "@/components/compat/app-icon";
import { useFolderTarget } from "@/components/compat/drop-store";
import { Plus } from "@/components/icons";
import { setupFraction } from "@/components/onboarding/apps-progress";
import { StatusDot } from "@/components/phone/status-dot";
import {
  clearLanded,
  useCompatIntent,
  useCompatLanded,
  useCompatStatus,
} from "@/hooks/use-compat";
import type { CompatApp } from "@/types/compat";

/** How long a finger rests on an icon before its sheet opens. */
const HOLD_MS = 450;
/** A finger that moves this far scrolls, it does not hold. */
const HOLD_SLOP_PX = 8;
/** The time of the landing in `compat.css`, with a little room. */
const LAND_MS = 700;

type AppPhase =
  "stopped" | "settingUp" | "opening" | "running" | "closing" | "failed";

/** What an app does now, with a tap that the backend has not answered yet. */
export function useAppPhase(app: CompatApp): AppPhase {
  const intent = useCompatIntent(app.id);
  if (intent === "close" && app.state !== "stopped") return "closing";
  if (intent === "open" && app.state !== "running") return "opening";
  if (app.state === "starting") return "opening";
  if (app.state === "running" || app.state === "closing") return app.state;
  if (app.settingUp) return "settingUp";
  return app.failure && app.failure.kind !== "cancelled" ? "failed" : "stopped";
}

/** Press and hold, without the tap that a release would make. */
function useHold(onHold: () => void) {
  const timer = useRef(0);
  const from = useRef({ x: 0, y: 0 });
  const held = useRef(false);

  const stop = () => window.clearTimeout(timer.current);
  useEffect(() => () => window.clearTimeout(timer.current), []);

  return {
    onPointerDown: (event: PointerEvent) => {
      held.current = false;
      if (event.button !== 0) return;
      from.current = { x: event.clientX, y: event.clientY };
      stop();
      timer.current = window.setTimeout(() => {
        held.current = true;
        onHold();
      }, HOLD_MS);
    },
    onPointerMove: (event: PointerEvent) => {
      const dx = event.clientX - from.current.x;
      const dy = event.clientY - from.current.y;
      if (Math.hypot(dx, dy) > HOLD_SLOP_PX) stop();
    },
    onPointerUp: stop,
    onPointerLeave: stop,
    onPointerCancel: stop,
    /** True for the click that ends a hold. */
    swallow: () => {
      stop();
      const was = held.current;
      held.current = false;
      return was;
    },
  };
}

/** How far the Android files are, around the icon of an app that waits. */
function SetupRing() {
  const setup = useCompatStatus()?.setup;
  return setup?.state === "running" ? (
    <ProgressRing value={setupFraction(setup)} />
  ) : (
    <BusyRing />
  );
}

/**
 * One app of the grid: its icon, the mark of its state and its name. The mark
 * has a line of its own, so a start never moves the name.
 */
export const AppTile = memo(function AppTile({
  app,
  focusable,
  onOpen,
  onMenu,
  onFocus,
}: {
  app: CompatApp;
  focusable: boolean;
  onOpen: (app: CompatApp) => void;
  onMenu: (app: CompatApp) => void;
  onFocus: (id: string) => void;
}) {
  const { t } = useTranslation();
  const phase = useAppPhase(app);
  const landed = useCompatLanded() === app.id;
  const folderOver = useFolderTarget() === app.id;
  const button = useRef<HTMLButtonElement>(null);
  const { swallow, ...hold } = useHold(() => onMenu(app));
  const busy = phase === "opening" || phase === "closing";

  useEffect(() => {
    if (!landed) return;
    button.current?.scrollIntoView({ block: "nearest", behavior: "smooth" });
    const timer = window.setTimeout(() => clearLanded(app.id), LAND_MS);
    return () => window.clearTimeout(timer);
  }, [landed, app.id]);

  return (
    <button
      ref={button}
      type="button"
      data-grid-item={app.id}
      data-app-id={app.id}
      data-busy={busy || phase === "settingUp" || undefined}
      data-folder-over={folderOver || undefined}
      tabIndex={focusable ? 0 : -1}
      aria-label={
        phase === "stopped"
          ? app.name
          : t("compat.tile", {
              name: app.name,
              state: t(`compat.state.${phase}`),
            })
      }
      onFocus={() => onFocus(app.id)}
      onClick={() => {
        if (!swallow() && !busy) onOpen(app);
      }}
      onContextMenu={(event) => {
        event.preventDefault();
        onMenu(app);
      }}
      className="app-tile"
      {...hold}
    >
      <span
        data-landed={landed || undefined}
        className="app-slot relative grid size-15 shrink-0 place-items-center"
      >
        {busy ? <BusyRing /> : null}
        {phase === "settingUp" ? <SetupRing /> : null}
        <AppIcon name={app.name} icon={app.icon} className="size-15" />
      </span>
      <span className="grid h-3 place-items-center" aria-hidden="true">
        {phase === "running" ? (
          <span className="bg-ink block size-[5px] rounded-full" />
        ) : phase === "failed" ? (
          <StatusDot status="error" size={10} />
        ) : null}
      </span>
      <span
        dir="auto"
        className="app-name text-ink line-clamp-2 w-full text-center text-xs"
      >
        {app.name}
      </span>
    </button>
  );
});

/** A file on its way into the library: its place, with a ring around it. */
export function ArrivalTile({ name }: { name: string }) {
  const { t } = useTranslation();
  return (
    <div
      role="status"
      aria-label={t("compat.tile", { name, state: t("compat.state.adding") })}
      className="app-tile"
      data-busy=""
    >
      <span className="app-slot relative grid size-15 shrink-0 place-items-center">
        <BusyRing />
        <EmptyIcon className="size-15" />
      </span>
      <span className="h-3" aria-hidden="true" />
      <span className="app-name text-muted w-full text-center text-xs">
        {t("compat.state.adding")}
      </span>
    </div>
  );
}

/** The last place of the grid: it asks for a file. */
export function AddTile({
  focusable,
  onPress,
  onFocus,
}: {
  focusable: boolean;
  onPress: () => void;
  onFocus: () => void;
}) {
  const { t } = useTranslation();
  return (
    <button
      type="button"
      data-grid-item="add"
      tabIndex={focusable ? 0 : -1}
      aria-label={t("compat.add.action")}
      onFocus={onFocus}
      onClick={onPress}
      className="app-tile"
    >
      <span className="app-slot grid size-15 shrink-0 place-items-center">
        <EmptyIcon className="size-15">
          <Plus className="text-ink size-6" />
        </EmptyIcon>
      </span>
      <span className="h-3" aria-hidden="true" />
      <span className="app-name text-muted w-full text-center text-xs">
        {t("compat.add.tile")}
      </span>
    </button>
  );
}
