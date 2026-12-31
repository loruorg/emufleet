"use client";

import type { TFunction } from "i18next";

import { commands } from "@/components/command-palette/registry";
import {
  announce,
  openBatchReport,
  openContactSheet,
  readOps,
  requestCheckpoint,
  requestWipe,
  runBatch,
  startClone,
  startFanOut,
  startRecording,
  stopAllInstances,
  stopRecording,
  takeFleetScreenshot,
  takeScreenshot,
} from "@/hooks/use-ops";
import { startHeadless } from "@/hooks/use-settings";
import {
  peekAvailability,
  peekNewestNamed,
  saveSnapshotFor,
  setBootPolicyFor,
} from "@/hooks/use-snapshots";
import { formatBytes } from "@/lib/format";
import type { BootPolicy } from "@/types/snapshot";

/**
 * Every operation these four surfaces own, behind the one door.
 *
 * `enabled` and `hint` read the ops store directly rather than closing over it,
 * so the whole command set is registered once per language instead of being
 * rebuilt on every progress tick — and a hint still shows the live number,
 * because the palette calls these while it renders.
 */
export function useOpsCommands(t: TFunction) {
  commands.useRegister(
    [
      /* ---------------------------------------------------------- device -- */
      {
        id: "ops.snapshot.save",
        group: "device",
        scope: "device",
        icon: "snapshot",
        order: 40,
        title: t("ops.commands.saveSnapshot"),
        keywords: ["snapshot", "checkpoint", "state", "save"],
        hint: () => checkpointName(),
        enabled: (ctx) =>
          ctx.device?.status === "running" && peekAvailability(ctx.device),
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          const name = checkpointName();
          const saved = await saveSnapshotFor(device.id, name);
          if (saved) announce(t("ops.live.snapshotSaved", { name }));
        },
      },
      {
        id: "ops.snapshot.restore",
        group: "device",
        scope: "device",
        icon: "restart",
        order: 41,
        title: t("ops.commands.restoreLast"),
        keywords: ["snapshot", "checkpoint", "load", "revert"],
        hint: (ctx) => peekNewestNamed(ctx.device?.id ?? null)?.name ?? null,
        enabled: (ctx) =>
          ctx.device?.status === "running" &&
          peekAvailability(ctx.device) &&
          peekNewestNamed(ctx.device.id) !== null,
        run: (ctx) => {
          const device = ctx.device;
          const newest = peekNewestNamed(device?.id ?? null);
          if (!device || !newest) return;
          ctx.close();
          requestCheckpoint({
            device,
            action: "restore",
            name: newest.name,
            label: newest.name,
          });
        },
      },
      {
        id: "ops.snapshot.cold",
        group: "device",
        scope: "device",
        order: 42,
        icon: "power",
        title: t("ops.commands.coldBoot"),
        keywords: ["boot", "policy", "reproducible", "wipe state"],
        run: (ctx) => {
          void applyPolicy(ctx.device?.id ?? null, { mode: "coldBoot" }, t);
          ctx.close();
        },
      },
      {
        id: "ops.snapshot.quick",
        group: "device",
        scope: "device",
        order: 43,
        icon: "bolt",
        title: t("ops.commands.quickBoot"),
        keywords: ["boot", "policy", "fast", "resume"],
        enabled: (ctx) => peekAvailability(ctx.device),
        run: (ctx) => {
          void applyPolicy(ctx.device?.id ?? null, { mode: "quickBoot" }, t);
          ctx.close();
        },
      },
      {
        id: "ops.device.wipe",
        group: "device",
        scope: "device",
        icon: "trash",
        order: 44,
        title: t("ops.commands.wipe"),
        keywords: ["factory", "reset", "erase", "userdata", "wipe"],
        enabled: (ctx) => ctx.device?.status === "stopped",
        run: (ctx) => {
          if (ctx.device) requestWipe(ctx.device);
          ctx.close();
        },
      },
      {
        id: "ops.clone.start",
        group: "device",
        scope: "device",
        icon: "clone",
        order: 45,
        title: t("ops.commands.clone"),
        keywords: ["copy", "duplicate", "fork"],
        hint: (ctx) => {
          const totals = readOps().clonePreflight[ctx.device?.id ?? ""]?.totals;
          return totals ? formatBytes(totals.bytes) : null;
        },
        enabled: (ctx) => ctx.device?.status === "stopped",
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          announce(t("ops.live.cloneStarted", { name: device.display_name }));
          const created = await startClone(device.id, null);
          if (created) {
            await ctx.refresh();
            announce(t("ops.live.cloneDone", { name: created.display_name }));
          }
        },
      },
      {
        id: "ops.instances.one",
        group: "device",
        scope: "device",
        icon: "fleet",
        order: 46,
        title: t("ops.commands.fanOut"),
        keywords: ["multi", "instance", "read-only", "fan out", "parallel"],
        hint: (ctx) =>
          String(
            readOps().instances.filter((row) => row.deviceId === ctx.device?.id)
              .length,
          ),
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          const report = await startFanOut(device.id, 1);
          if (report) {
            announce(
              t("ops.live.instancesStarted", { count: report.started.length }),
            );
          }
        },
      },
      {
        id: "ops.instances.stopAll",
        group: "device",
        scope: "device",
        icon: "stop",
        order: 47,
        title: t("ops.commands.stopInstances"),
        keywords: ["multi", "instance", "stop", "kill"],
        enabled: (ctx) =>
          readOps().instances.some((row) => row.deviceId === ctx.device?.id),
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          const ok = await stopAllInstances(device.id);
          if (ok) announce(t("ops.live.instanceStopped"));
        },
      },
      {
        id: "ops.capture.screenshot",
        group: "device",
        scope: "device",
        icon: "camera",
        order: 48,
        title: t("ops.commands.screenshot"),
        keywords: ["screenshot", "png", "capture", "picture"],
        enabled: (ctx) => ctx.device?.status === "running",
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          const shot = await takeScreenshot(device.id);
          if (shot) announce(t("ops.live.shotTaken"));
        },
      },
      {
        id: "ops.capture.record",
        group: "device",
        scope: "device",
        icon: "record",
        order: 49,
        title: t("ops.commands.record"),
        keywords: ["record", "video", "screen", "mp4"],
        enabled: (ctx) =>
          ctx.device?.status === "running" &&
          liveRecording(ctx.device.id) === null,
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          const started = await startRecording(device.id);
          if (started) announce(t("ops.live.recordingStarted"));
        },
      },
      {
        id: "ops.capture.stopRecording",
        group: "device",
        scope: "device",
        icon: "stop",
        order: 50,
        title: t("ops.commands.stopRecording"),
        keywords: ["record", "stop", "finish", "video"],
        enabled: (ctx) => liveRecording(ctx.device?.id ?? null) !== null,
        run: async (ctx) => {
          const live = liveRecording(ctx.device?.id ?? null);
          if (!live) return;
          ctx.close();
          const done = await stopRecording(live);
          if (done) {
            announce(
              t("ops.live.recordingStopped", { count: done.files.length }),
            );
          }
        },
      },

      /* ----------------------------------------------------------- fleet -- */
      {
        id: "ops.capture.fleet",
        group: "fleet",
        icon: "camera",
        order: 60,
        title: t("ops.commands.fleetScreenshot"),
        keywords: ["fleet", "every", "all", "screenshot", "contact sheet"],
        hint: (ctx) =>
          String(
            ctx.allDevices.filter((device) => device.status === "running")
              .length,
          ),
        enabled: (ctx) =>
          ctx.allDevices.some((device) => device.status === "running"),
        run: async (ctx) => {
          ctx.close();
          const set = await takeFleetScreenshot();
          if (set) {
            announce(
              t("ops.live.fleetShot", {
                count: set.shots.length,
                attempted: set.attempted,
              }),
            );
          }
        },
      },
      {
        id: "ops.capture.showLast",
        group: "fleet",
        order: 61,
        title: t("ops.capture.showLast"),
        keywords: ["fleet", "capture", "sheet", "again"],
        enabled: () => readOps().fleetSet !== null,
        run: (ctx) => {
          openContactSheet();
          ctx.close();
        },
      },
      {
        id: "ops.batch.start",
        group: "fleet",
        icon: "play",
        order: 62,
        title: t("ops.commands.batchStart"),
        keywords: ["batch", "selection", "start", "boot", "many"],
        hint: (ctx) =>
          t("ops.commands.selected", { count: ctx.devices.length }),
        enabled: (ctx) => ctx.devices.length > 0,
        run: async (ctx) => {
          const devices = ctx.devices;
          const refresh = ctx.refresh;
          ctx.close();
          announce(
            t("ops.live.batchStarted", {
              operation: t("ops.batch.operation.start"),
              total: devices.length,
            }),
          );
          await runBatch({ kind: "start", headless: startHeadless() }, devices);
          await refresh();
        },
      },
      {
        id: "ops.batch.stop",
        group: "fleet",
        icon: "stop",
        order: 63,
        title: t("ops.commands.batchStop"),
        keywords: ["batch", "selection", "stop", "halt", "many"],
        hint: (ctx) =>
          t("ops.commands.selected", { count: ctx.devices.length }),
        enabled: (ctx) => ctx.devices.length > 0,
        run: async (ctx) => {
          const devices = ctx.devices;
          const refresh = ctx.refresh;
          ctx.close();
          announce(
            t("ops.live.batchStarted", {
              operation: t("ops.batch.operation.stop"),
              total: devices.length,
            }),
          );
          await runBatch({ kind: "stop" }, devices);
          await refresh();
        },
      },
      {
        id: "ops.batch.snapshot",
        group: "fleet",
        icon: "snapshot",
        order: 64,
        title: t("ops.commands.batchSnapshot"),
        keywords: ["batch", "selection", "checkpoint", "snapshot", "many"],
        hint: () => checkpointName(),
        enabled: (ctx) =>
          ctx.devices.some((device) => device.status === "running"),
        run: async (ctx) => {
          const devices = ctx.devices;
          ctx.close();
          const name = checkpointName();
          announce(
            t("ops.live.batchStarted", {
              operation: t("ops.batch.operation.snapshotSave"),
              total: devices.length,
            }),
          );
          await runBatch({ kind: "snapshotSave", name }, devices);
        },
      },
      {
        id: "ops.batch.report",
        group: "fleet",
        order: 65,
        title: t("ops.commands.batchReport"),
        keywords: ["batch", "report", "result", "failures"],
        enabled: () => readOps().batch !== null,
        run: (ctx) => {
          openBatchReport();
          ctx.close();
        },
      },
    ],
    [t],
  );
}

/* -------------------------------------------------------------------------
 * Helpers
 * ---------------------------------------------------------------------- */

/** `check-0829-1412` — a name that is legal, sortable and never a duplicate. */
function checkpointName(): string {
  const now = new Date();
  const pad = (value: number) => String(value).padStart(2, "0");
  return `check-${pad(now.getMonth() + 1)}${pad(now.getDate())}-${pad(now.getHours())}${pad(now.getMinutes())}${pad(now.getSeconds())}`;
}

/** The id of the live recording on a device, or null. */
function liveRecording(deviceId: string | null): string | null {
  if (!deviceId) return null;
  const found = readOps().recordings.find(
    (recording) =>
      recording.deviceId === deviceId &&
      (recording.state === "preparing" ||
        recording.state === "recording" ||
        recording.state === "finishing"),
  );
  return found?.id ?? null;
}

async function applyPolicy(
  deviceId: string | null,
  policy: BootPolicy,
  t: TFunction,
) {
  if (!deviceId) return;
  const ok = await setBootPolicyFor(deviceId, policy);
  if (ok) {
    announce(
      t("ops.live.policySet", {
        mode:
          policy.mode === "namedSnapshot"
            ? policy.name
            : t(`ops.snapshots.${policy.mode}`),
      }),
    );
  }
}
