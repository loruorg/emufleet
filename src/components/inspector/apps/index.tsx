"use client";

/**
 * The apps, files, log and shell surface.
 *
 * It renders nothing of its own. Everything it contributes goes through the
 * shell's registries — four device sections, the log screen, one app screen,
 * one status-bar item and a handful of palette commands — so no shell file is
 * edited to add any of it.
 *
 * The status-bar item is load-bearing rather than decorative: it is what
 * mounts the window's drag-and-drop host INSIDE the shell provider, which is
 * the only way this surface can see the selection a dropped APK should
 * install on.
 */

import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";

import {
  type CommandContext,
  type CommandEntry,
  commands,
} from "@/components/command-palette/registry";
import { DropHost } from "@/components/inspector/apps/drop-host";
import {
  FilesSection,
  FilesSummary,
} from "@/components/inspector/apps/files-section";
import {
  baseName,
  installTargets,
  readInstall,
  runInstall,
} from "@/components/inspector/apps/install-store";
import {
  LogcatSection,
  LogcatSummary,
} from "@/components/inspector/apps/logcat-section";
import { LogsPane } from "@/components/inspector/apps/logs-pane";
import { PackageScreen } from "@/components/inspector/apps/package-screen";
import { AppsSection } from "@/components/inspector/apps/packages-section";
import { shortName } from "@/components/inspector/apps/parts";
import { ShellSection } from "@/components/inspector/apps/shell-section";
import { Body } from "@/components/inspector/kit";
import {
  inspectorSections,
  panes,
  SECTION_BAND,
  screens,
  statusItems,
} from "@/components/shell/shell-context";
import { Empty } from "@/components/ui/states";
import {
  clearLogcatView,
  isLive,
  readLogcat,
  startLogcatSession,
  stopLogcatSession,
} from "@/hooks/use-logcat";
import { invalidatePackages, usePackages } from "@/hooks/use-packages";
import type { Device } from "@/types/device";

export function AppsSurface() {
  const { t } = useTranslation();

  panes.useRegister(
    [
      {
        id: "logs",
        order: 40,
        icon: "logcat",
        label: t("inspectorApps.logcat.pane"),
        screen: true,
        render: () => <LogsPane />,
      },
    ],
    [t],
  );

  screens.useRegister(
    [
      {
        id: "apps.package",
        title: (params) => shortName(params.package ?? ""),
        render: (params) => (
          <PackageScreen
            deviceId={params.device ?? ""}
            packageName={params.package ?? ""}
          />
        ),
      },
    ],
    [],
  );

  statusItems.useRegister(
    [{ id: "apps.install", order: 30, render: () => <DropHost /> }],
    [],
  );

  inspectorSections.useRegister(
    [
      {
        id: "apps.packages",
        order: SECTION_BAND.contents,
        title: t("inspectorApps.sections.packages"),
        summary: (device) => <PackageCount device={device} />,
        render: (device) => <AppsSection device={device} />,
      },
      {
        id: "apps.files",
        order: SECTION_BAND.contents + 1,
        title: t("inspectorApps.sections.files"),
        summary: (device) => <FilesSummary device={device} t={t} />,
        render: (device) =>
          device.status === "running" ? (
            <FilesSection device={device} />
          ) : (
            <NotRunning device={device} t={t} />
          ),
      },
      {
        id: "logs.logcat",
        order: SECTION_BAND.contents + 2,
        title: t("inspectorApps.sections.logcat"),
        summary: (device) => <LogcatSummary device={device} t={t} />,
        render: (device) => <LogcatSection device={device} />,
      },
      {
        id: "apps.shell",
        order: SECTION_BAND.contents + 3,
        title: t("inspectorApps.sections.shell"),
        render: (device) =>
          device.status === "running" ? (
            <ShellSection device={device} />
          ) : (
            <NotRunning device={device} t={t} />
          ),
      },
    ],
    [t],
  );

  commands.useRegister(buildCommands(t), [t]);

  return null;
}

/** A section that needs a running device says so, instead of hiding (I10). */
function NotRunning({ device, t }: { device: Device; t: TFunction }) {
  return (
    <Body>
      <Empty>
        {t("inspectorApps.notRunning", { name: device.display_name })}
      </Empty>
    </Body>
  );
}

/* -------------------------------------------------------------------------
 * The header readout
 * ---------------------------------------------------------------------- */

/**
 * The installed-app count, from cache only.
 *
 * `enabled: false` means this never starts a read of its own — a row on the
 * device screen must not cost an `adb shell pm list packages` for every
 * device the user opens. It shows a number once the section has read one.
 */
function PackageCount({ device }: { device: Device }) {
  const { t } = useTranslation();
  const list = usePackages(device.id, "third_party", false);
  if (list.state !== "ready") return null;
  return (
    <span>
      {t("inspectorApps.packages.summary", { count: list.entries.length })}
    </span>
  );
}

/* -------------------------------------------------------------------------
 * Commands
 * ---------------------------------------------------------------------- */

function buildCommands(t: TFunction): CommandEntry[] {
  return [
    {
      id: "apps.install",
      group: "fleet",
      icon: "package",
      order: 50,
      title: t("inspectorApps.commands.installFleet"),
      keywords: ["apk", "sideload", "deploy", "install"],
      hint: () => {
        const path = readInstall().path;
        return path ? baseName(path) : null;
      },
      enabled: (ctx) =>
        readInstall().path.trim().length > 0 && targetsFor(ctx).length > 0,
      run: (ctx) => {
        const targets = targetsFor(ctx);
        ctx.close();
        void runInstall(targets.map((device) => device.id));
      },
    },
    {
      id: "apps.refreshPackages",
      group: "device",
      scope: "device",
      icon: "restart",
      order: 51,
      title: t("inspectorApps.commands.refreshPackages"),
      keywords: ["packages", "apps", "reload", "pm list"],
      run: (ctx) => {
        if (ctx.device) invalidatePackages(ctx.device.id);
        ctx.close();
      },
    },
    {
      id: "logs.start",
      group: "device",
      scope: "device",
      icon: "logcat",
      order: 60,
      title: t("inspectorApps.commands.startLogcat"),
      keywords: ["logcat", "follow", "tail", "log"],
      enabled: (ctx) =>
        ctx.device !== null &&
        ctx.device.status === "running" &&
        !isLive(readLogcat(ctx.device.id).state),
      run: (ctx) => {
        const device = ctx.device;
        if (!device) return;
        ctx.close();
        ctx.setPane("logs");
        void startLogcatSession(device.id, { from_now: false });
      },
    },
    {
      id: "logs.stop",
      group: "device",
      scope: "device",
      icon: "stop",
      order: 61,
      title: t("inspectorApps.commands.stopLogcat"),
      keywords: ["logcat", "stop", "log"],
      enabled: (ctx) =>
        ctx.device !== null && isLive(readLogcat(ctx.device.id).state),
      run: (ctx) => {
        const device = ctx.device;
        if (!device) return;
        ctx.close();
        void stopLogcatSession(device.id);
      },
    },
    {
      id: "logs.clear",
      group: "device",
      scope: "device",
      order: 62,
      title: t("inspectorApps.commands.clearLog"),
      keywords: ["logcat", "clear", "empty"],
      hint: (ctx) =>
        ctx.device ? String(readLogcat(ctx.device.id).records.length) : null,
      run: (ctx) => {
        if (ctx.device) clearLogcatView(ctx.device.id);
        ctx.close();
      },
    },
    {
      id: "view.logs",
      group: "view",
      icon: "logcat",
      order: 33,
      title: t("inspectorApps.commands.openLogs"),
      keywords: ["logcat", "log", "crashes", "bugreport"],
      run: (ctx) => {
        ctx.setPane("logs");
        ctx.close();
      },
    },
  ];
}

/** The devices a palette-run install would land on: the selection, or all running. */
function targetsFor(ctx: CommandContext): Device[] {
  return installTargets(
    ctx.allDevices,
    ctx.devices.map((device) => device.id),
  );
}
