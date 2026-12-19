"use client";

import { useTranslation } from "react-i18next";
import {
  CaptureBody,
  CaptureSummary,
} from "@/components/inspector/ops/capture-section";
import {
  CloneBody,
  CloneSummary,
} from "@/components/inspector/ops/clone-section";
import { useOpsCommands } from "@/components/inspector/ops/commands";
import {
  InstancesBody,
  InstancesSummary,
} from "@/components/inspector/ops/instances-section";
import { OpsHost } from "@/components/inspector/ops/ops-host";
import {
  SnapshotSummary,
  SnapshotsBody,
} from "@/components/inspector/ops/snapshots-section";
import {
  inspectorSections,
  SECTION_BAND,
  statusItems,
} from "@/components/shell/shell-context";

/**
 * Checkpoints, instances, clone and capture: registered, not wired.
 *
 * One call mounts four device sections, the always-on host that owns the
 * subscriptions, the batch ring and the fleet sheets, and every palette
 * command these surfaces expose. Nothing in the shell needs editing for any
 * of it.
 *
 * The host is a status-bar ITEM: the phone status bar renders `statusItems`,
 * which keeps it mounted inside the shell for the whole session. It draws
 * nothing there while no batch runs.
 */
export function OpsSurface() {
  const { t } = useTranslation();

  inspectorSections.useRegister(
    [
      {
        id: "ops.snapshots",
        order: SECTION_BAND.ops,
        title: t("ops.snapshots.title"),
        summary: (device) => <SnapshotSummary device={device} t={t} />,
        render: (device) => <SnapshotsBody device={device} t={t} />,
      },
      {
        id: "ops.instances",
        order: SECTION_BAND.ops + 1,
        title: t("ops.instances.title"),
        summary: (device) => <InstancesSummary device={device} t={t} />,
        render: (device) => <InstancesBody device={device} t={t} />,
      },
      {
        id: "ops.clone",
        order: SECTION_BAND.ops + 2,
        title: t("ops.clone.title"),
        summary: (device) => <CloneSummary device={device} />,
        render: (device) => <CloneBody device={device} t={t} />,
      },
      {
        id: "ops.capture",
        order: SECTION_BAND.ops + 3,
        title: t("ops.capture.title"),
        summary: (device) => <CaptureSummary device={device} t={t} />,
        render: (device) => <CaptureBody device={device} t={t} />,
      },
    ],
    [t],
  );

  statusItems.useRegister(
    [{ id: "ops.host", order: 30, render: () => <OpsHost t={t} /> }],
    [t],
  );

  useOpsCommands(t);
  return null;
}
