"use client";

import type { TFunction } from "i18next";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";

import { FolderField } from "@/components/folder/folder-field";
import { Group, Pill } from "@/components/phone/screen";
import { messageOf } from "@/hooks/use-fleet";
import {
  confirmDeviceFolder,
  setDeviceFolder,
  useDeviceFolder,
} from "@/hooks/use-folder";
import { formatCount } from "@/lib/format";
import { showErrorToast } from "@/lib/toast-utils";
import type { FolderStatus } from "@/types/folder";

/** The folder of one emulator, as a group of its own. */
export function DeviceFolderGroup({ deviceId }: { deviceId: string }) {
  const { t } = useTranslation();
  const folder = useDeviceFolder(deviceId);
  if (!folder) return null;

  const confirm = (remove = false) =>
    void confirmDeviceFolder(deviceId, remove).catch((failure) =>
      showErrorToast(t("folder.changeFailed"), messageOf(failure)),
    );

  return (
    <Group footer={folder.path ? t("folder.where") : undefined}>
      <FolderField
        value={folder.path}
        onChange={(path) => setDeviceFolder(deviceId, path)}
        note={(choose) => note(folder.status, t, confirm, choose)}
      />
    </Group>
  );
}

/** What there is to tell, and the button that fixes it. */
function note(
  status: FolderStatus,
  t: TFunction,
  confirm: (remove?: boolean) => void,
  choose: () => void,
): ReactNode {
  switch (status.kind) {
    case "idle":
      return null;
    case "copying":
      return (
        <span role="status" className="font-data">
          {status.total > 1
            ? t("folder.copying", {
                done: formatCount(status.done),
                total: formatCount(status.total),
              })
            : t("folder.copyingOne", {
                percent: Math.floor(
                  (status.bytes / Math.max(status.totalBytes, 1)) * 100,
                ),
              })}
        </span>
      );
    case "gone":
      return (
        <Problem text={t("folder.gone")} fix={t("folder.choose")} on={choose} />
      );
    case "denied":
      return (
        <Problem
          text={t("folder.denied")}
          fix={t("folder.choose")}
          on={choose}
        />
      );
    case "tooMany":
      return (
        <Problem
          text={t("folder.tooMany", { limit: formatCount(status.limit) })}
          fix={t("folder.choose")}
          on={choose}
        />
      );
    case "empty":
      return (
        <Problem
          text={t("folder.empty")}
          fix={t("folder.copyBack")}
          on={() => confirm()}
          other={t("folder.deleteToo")}
          onOther={() => confirm(true)}
        />
      );
    case "large": {
      const fits = status.bytes <= status.free;
      return (
        <Problem
          text={t(fits ? "folder.large" : "folder.tooLarge", {
            size: gigabytes(status.bytes),
            free: gigabytes(status.free),
          })}
          fix={t(fits ? "folder.copy" : "folder.copyWhatFits")}
          on={() => confirm()}
        />
      );
    }
    case "full":
      return (
        <Problem
          text={t("folder.full", {
            count: status.count,
            files: formatCount(status.count),
          })}
          fix={t("folder.retry")}
          on={() => confirm()}
        />
      );
    case "names":
      return (
        <Problem
          text={t("folder.names", {
            count: status.count,
            names: listOf(status, t),
          })}
          fix={t("folder.ok")}
          on={() => confirm()}
        />
      );
    case "unread":
      return (
        <Problem
          text={t("folder.unread", { names: listOf(status, t) })}
          fix={t("folder.ok")}
          on={() => confirm()}
        />
      );
    case "staying":
      return (
        <Problem
          text={t("folder.staying", {
            count: status.count,
            names: listOf(status, t),
          })}
          fix={t("folder.ok")}
          on={() => confirm()}
        />
      );
  }
}

function Problem({
  text,
  fix,
  on,
  other,
  onOther,
}: {
  text: string;
  fix: string;
  on: () => void;
  other?: string;
  onOther?: () => void;
}) {
  return (
    <div role="alert" className="flex flex-col items-start gap-2 pb-1">
      <p className="break-words [overflow-wrap:anywhere]">{text}</p>
      <div className="flex flex-wrap gap-2">
        <Pill size="sm" onClick={on}>
          {fix}
        </Pill>
        {other ? (
          <Pill size="sm" tone="ghost" data-destructive="" onClick={onOther}>
            {other}
          </Pill>
        ) : null}
      </div>
    </div>
  );
}

/** The first names, then how many more there are. */
function listOf(
  { count, names }: { count: number; names: string[] },
  t: TFunction,
): string {
  const shown = names.slice(0, 3).map((name) => name.split("/").at(-1) ?? name);
  const more = count - shown.length;
  const list = shown.join(", ");
  return more > 0 ? t("folder.more", { list, count: more }) : list;
}

/** A size as a disk shows it, with one decimal below 10 GB. */
function gigabytes(bytes: number): string {
  const size = bytes / 1e9;
  return `${size < 10 ? size.toFixed(1) : Math.round(size)} GB`;
}
