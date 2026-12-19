"use client";

import { useState } from "react";
import { useTranslation } from "react-i18next";

import { specFromSelection } from "@/components/fleet/sync-model";
import { createSyncGroup } from "@/components/fleet/sync-store";
import { Pause, Play, Stop } from "@/components/icons";
import { Pill } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import { refreshFleet } from "@/hooks/use-devices";
import { messageOf } from "@/hooks/use-fleet";
import { runBatch } from "@/hooks/use-ops";
import { usePausedIds } from "@/hooks/use-paused";
import { startHeadless } from "@/hooks/use-settings";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import type { Device } from "@/types/device";

const STARTABLE = new Set(["stopped", "error"]);
const STOPPABLE = new Set(["running", "booting", "not_responding"]);

/**
 * The commands for a selection of devices, over the tab bar while devices
 * are selected. Start and Stop run one batch (its report opens in the status
 * bar); Sync makes a group in which the focused device leads.
 */
export function BatchDock({
  devices,
  all,
  focusedId,
  onSelectAll,
  onClear,
}: {
  /** The selected devices, focused last. */
  devices: Device[];
  all: Device[];
  focusedId: string | null;
  onSelectAll: () => void;
  onClear: () => void;
}) {
  const { t } = useTranslation();
  const { push } = useShell();
  const [busy, setBusy] = useState(false);
  const startable = devices.filter((device) => STARTABLE.has(device.status));
  const stoppable = devices.filter((device) => STOPPABLE.has(device.status));
  // One control: Pause while a selected device runs, else Resume.
  const pausedIds = usePausedIds();
  const running = devices.filter((device) => device.status === "running");
  const pausable = running.filter((device) => !pausedIds.has(device.id));
  const resumable = running.filter((device) => pausedIds.has(device.id));
  const pausing = pausable.length > 0 || resumable.length === 0;
  const leader = devices.find((device) => device.id === focusedId);

  const batch = async (run: () => Promise<unknown>) => {
    setBusy(true);
    try {
      await run();
    } finally {
      setBusy(false);
      await refreshFleet();
    }
  };

  const group = async () => {
    const spec = specFromSelection(
      devices.map((device) => device.id),
      focusedId,
      t("fleet.sync.defaultName", {
        name: (leader ?? devices[0])?.display_name ?? "",
        count: devices.length - 1,
      }),
    );
    if (!spec) return;
    setBusy(true);
    try {
      const created = await createSyncGroup(spec);
      showSuccessToast(t("fleet.sync.created", { name: created.name }));
      push("sync-groups");
    } catch (failure) {
      showErrorToast(t("fleet.sync.failed"), messageOf(failure));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section
      aria-label={t("fleet.selected", { count: devices.length })}
      className="bg-float cast absolute inset-x-3 bottom-[calc(var(--bar-bottom)+0.75rem)] z-20 rounded-xl px-3 pt-2.5 pb-3"
    >
      <div className="flex items-center justify-between gap-2 px-1 pb-2">
        <p className="text-ink text-sm" aria-live="polite">
          {t("fleet.selected", { count: devices.length })}
        </p>
        <div className="flex gap-1">
          {devices.length < all.length ? (
            <Pill tone="ghost" size="sm" onClick={onSelectAll}>
              {t("fleet.selectAll")}
            </Pill>
          ) : null}
          <Pill tone="ghost" size="sm" onClick={onClear}>
            {t("fleet.clear")}
          </Pill>
        </div>
      </div>
      <div className="flex gap-2">
        <Pill
          tone="solid"
          className="flex-1"
          disabled={busy || startable.length === 0}
          onClick={() =>
            void batch(() =>
              runBatch({ kind: "start", headless: startHeadless() }, startable),
            )
          }
        >
          <Play className="size-4" />
          {t("fleet.start")}
        </Pill>
        <Pill
          tone="soft"
          className="flex-1"
          disabled={busy || stoppable.length === 0}
          onClick={() =>
            void batch(() => runBatch({ kind: "stop" }, stoppable))
          }
        >
          <Stop className="size-4" />
          {t("fleet.stop")}
        </Pill>
        <Pill
          tone="soft"
          className="flex-1"
          disabled={busy || (pausing ? pausable : resumable).length === 0}
          onClick={() =>
            void batch(() =>
              pausing
                ? runBatch({ kind: "pause" }, pausable)
                : runBatch({ kind: "resume" }, resumable),
            )
          }
        >
          {pausing ? <Pause className="size-4" /> : <Play className="size-4" />}
          {pausing ? t("vmstate.pause") : t("vmstate.resume")}
        </Pill>
        <Pill
          tone="soft"
          className="flex-1"
          disabled={busy || devices.length < 2}
          title={devices.length < 2 ? t("fleet.groupHint") : undefined}
          onClick={() => void group()}
        >
          {t("fleet.group")}
        </Pill>
      </div>
    </section>
  );
}
