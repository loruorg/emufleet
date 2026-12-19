"use client";

import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { commands } from "@/components/command-palette/registry";
import {
  DiskBody,
  DiskSummary,
} from "@/components/inspector/device/disk-section";
import {
  HardwareBody,
  HardwareSummary,
} from "@/components/inspector/device/hardware-section";
import {
  IdentityBody,
  IdentitySummary,
} from "@/components/inspector/device/identity-section";
import {
  inspectorSections,
  SECTION_BAND,
} from "@/components/shell/shell-context";
import { hardwareResource, limitsResource } from "@/hooks/use-device-hardware";
import {
  diskResource,
  finishResize,
  peekPending,
  rollbackResize,
} from "@/hooks/use-disk";
import { isActiveStatus } from "@/lib/device-status";
import { ellipsizeMiddle, formatBytes } from "@/lib/format";
import { showSuccessToast } from "@/lib/toast-utils";

/**
 * The device surface: identity, the hardware editor and the disk resize.
 *
 * Three sections and five commands, all registered through the shell's own
 * registries, so no shell file is edited to add them. Every section is closed
 * on first sight and carries a live summary on its header, which is what makes
 * a closed section still worth its row.
 */
export function DeviceSurface() {
  const { t } = useTranslation();
  useDeviceInspector(t);
  return null;
}

function useDeviceInspector(t: TFunction) {
  inspectorSections.useRegister(
    [
      {
        id: "device.identity",
        order: SECTION_BAND.identity,
        title: t("deviceInspector.identity.title"),
        summary: (device) => <IdentitySummary device={device} t={t} />,
        render: (device) => <IdentityBody device={device} t={t} />,
      },
      {
        id: "device.hardware",
        order: SECTION_BAND.identity + 1,
        title: t("deviceInspector.hardware.title"),
        summary: (device) => <HardwareSummary device={device} t={t} />,
        render: (device) => <HardwareBody device={device} t={t} />,
      },
      {
        id: "device.disk",
        order: SECTION_BAND.identity + 2,
        title: t("deviceInspector.disk.title"),
        summary: (device) => <DiskSummary device={device} t={t} />,
        render: (device) => <DiskBody device={device} t={t} />,
      },
    ],
    [t],
  );

  commands.useRegister(
    [
      {
        id: "device.avd.copyName",
        group: "device",
        scope: "device",
        order: 40,
        icon: "clone",
        title: t("deviceInspector.commands.copyAvdName"),
        keywords: ["avd", "clipboard", "name", "emulator -avd"],
        hint: (ctx) => ctx.device?.avd_name ?? null,
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          try {
            await navigator.clipboard.writeText(device.avd_name);
            showSuccessToast(t("deviceInspector.commands.copyAvdNameDone"));
          } catch (error) {
            toast.error(t("deviceInspector.identity.copyFailed"), {
              description: String(error),
            });
          }
        },
      },
      {
        id: "device.avd.copyPath",
        group: "device",
        scope: "device",
        order: 41,
        icon: "clone",
        title: t("deviceInspector.commands.copyAvdPath"),
        keywords: ["avd", "directory", "config.ini", "folder", "clipboard"],
        hint: (ctx) => {
          const path = ctx.device
            ? hardwareResource.peek(ctx.device.id)?.avd_path
            : null;
          return path ? ellipsizeMiddle(path, 26) : null;
        },
        enabled: (ctx) =>
          ctx.device !== null && hardwareResource.peek(ctx.device.id) !== null,
        run: async (ctx) => {
          const path = ctx.device
            ? hardwareResource.peek(ctx.device.id)?.avd_path
            : null;
          if (!path) return;
          ctx.close();
          try {
            await navigator.clipboard.writeText(path);
            showSuccessToast(t("deviceInspector.commands.copyAvdPathDone"));
          } catch (error) {
            toast.error(t("deviceInspector.identity.copyFailed"), {
              description: String(error),
            });
          }
        },
      },
      {
        id: "device.disk.finish",
        group: "device",
        scope: "device",
        order: 42,
        icon: "disk",
        title: t("deviceInspector.commands.finishResize"),
        keywords: ["resize2fs", "guest", "partition", "grow", "data"],
        hint: (ctx) => {
          const pending = ctx.device ? peekPending(ctx.device.id) : null;
          return pending ? formatBytes(pending.targetBytes) : null;
        },
        enabled: (ctx) =>
          ctx.device !== null &&
          ctx.device.status === "running" &&
          peekPending(ctx.device.id) !== null,
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          const pending = peekPending(device.id);
          if (!pending) return;
          ctx.close();
          try {
            const guest = await finishResize(device.id);
            if (guest.resized) {
              showSuccessToast(
                t("deviceInspector.disk.finished", {
                  value: formatBytes(guest.data_bytes ?? pending.targetBytes),
                }),
              );
            } else {
              toast.error(t("deviceInspector.disk.finishFailed"), {
                description: guest.detail,
              });
            }
          } catch (error) {
            toast.error(t("deviceInspector.disk.finishFailed"), {
              description: String(error),
            });
          }
        },
      },
      {
        id: "device.disk.undo",
        group: "device",
        scope: "device",
        order: 43,
        icon: "disk",
        title: t("deviceInspector.commands.undoResize"),
        keywords: ["rollback", "shrink", "revert", "partition"],
        hint: (ctx) => {
          const pending = ctx.device ? peekPending(ctx.device.id) : null;
          return pending ? formatBytes(pending.previousBytes) : null;
        },
        enabled: (ctx) =>
          ctx.device !== null &&
          !isActiveStatus(ctx.device.status) &&
          peekPending(ctx.device.id) !== null,
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          try {
            await rollbackResize(device.id);
            showSuccessToast(t("deviceInspector.disk.rolledBack"));
          } catch (error) {
            toast.error(t("deviceInspector.disk.rollbackFailed"), {
              description: String(error),
            });
          }
        },
      },
      {
        id: "device.avd.reload",
        group: "device",
        scope: "device",
        order: 44,
        icon: "restart",
        title: t("deviceInspector.commands.reload"),
        keywords: ["config.ini", "hardware", "disk", "reread", "refresh"],
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          await Promise.all([
            hardwareResource.reload(device.id),
            limitsResource.reload(device.id),
            diskResource.reload(device.id),
          ]);
        },
      },
    ],
    [t],
  );
}
