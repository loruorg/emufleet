"use client";

import { useTranslation } from "react-i18next";

import { jobStatus } from "@/components/images/download-row";
import { tools, useLedger, useRead } from "@/components/images/library-store";
import { licenceNeeded } from "@/components/images/licence-gate";
import { LIBRARY } from "@/components/images/view-state";
import { Group, Pill, Row } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import { startDownload, useDownloads } from "@/hooks/download-store";
import { revisionLabel, type ToolStatus } from "@/types/sdk";

/**
 * The emulator and the platform tools, with Update when Google has a newer
 * revision. An update replaces the tool, so the backend refuses it while a
 * device runs, and the downloads list shows that reason.
 */
export function ToolsGroup({ sdkPath }: { sdkPath: string }) {
  const { t } = useTranslation();
  const read = useRead(tools, sdkPath);
  if (read.state === "error") {
    return (
      <Group title={t("library.tools.title")}>
        <Row label={t("library.tools.unread")} description={read.error} />
      </Group>
    );
  }
  if (!read.data) return null;
  return (
    <Group title={t("library.tools.title")}>
      {read.data.map((tool) => (
        <ToolRow key={tool.package} tool={tool} sdkPath={sdkPath} />
      ))}
    </Group>
  );
}

function ToolRow({ tool, sdkPath }: { tool: ToolStatus; sdkPath: string }) {
  const { t } = useTranslation();
  const { push } = useShell();
  const ledger = useLedger(sdkPath);
  const { byPackage } = useDownloads();
  const job = byPackage[tool.package];
  const running = job !== undefined && !job.terminal;
  const installed = tool.installed_revision
    ? t("library.tools.revision", {
        revision: revisionLabel(tool.installed_revision),
      })
    : t("library.tools.unknownRevision");
  const licence = licenceNeeded(tool.license_id, ledger);

  return (
    <Row
      label={tool.display_name}
      description={
        running ? jobStatus(job, t) : job?.error ? job.error : installed
      }
    >
      {tool.update_available && tool.available_revision && !running ? (
        <Pill
          size="sm"
          tone="solid"
          onClick={() =>
            licence
              ? push(LIBRARY.licence, { id: licence })
              : void startDownload(tool.package, sdkPath)
          }
        >
          {licence
            ? t("library.action.licenceFirst")
            : t("library.action.updateTo", {
                revision: revisionLabel(tool.available_revision),
              })}
        </Pill>
      ) : null}
    </Row>
  );
}
