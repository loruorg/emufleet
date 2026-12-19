"use client";

/**
 * One log line in full, under the list.
 *
 * A row shows one or three lines of a message; a stack frame or a JSON blob
 * is longer. The detail shows all of it, wrapped and selectable, with the
 * fields above it and a control that copies the line exactly as logcat
 * printed it.
 */

import type { TFunction } from "i18next";

import { Close } from "@/components/icons";
import { CopyButton } from "@/components/inspector/kit";
import { RoundButton } from "@/components/phone/screen";
import type { LogRecord } from "@/types/logs";
import { levelLetter } from "@/types/logs";

/** The line as logcat printed it, for the clipboard. */
export function rawLine(record: LogRecord): string {
  if (record.kind !== "entry") return record.message;
  const level = record.level === null ? "?" : levelLetter(record.level);
  return [
    record.timestamp ?? "",
    String(record.pid ?? ""),
    String(record.tid ?? ""),
    level,
    `${record.tag ?? ""}:`,
    record.message,
  ]
    .filter((part) => part.length > 0)
    .join(" ");
}

export function LogDetail({
  record,
  onClose,
  t,
}: {
  record: LogRecord;
  onClose: () => void;
  t: TFunction;
}) {
  const fields = [
    record.timestamp,
    record.pid !== null
      ? t("inspectorApps.logcat.detailPid", {
          pid: record.pid,
          tid: record.tid ?? record.pid,
        })
      : null,
    record.tag,
  ].filter((field): field is string => Boolean(field));

  return (
    <section
      aria-label={t("inspectorApps.logcat.detail")}
      className="flex flex-col gap-1"
    >
      <div className="flex items-center gap-1">
        <p className="font-data text-muted min-w-0 flex-1 truncate text-xs">
          {fields.join(" · ")}
        </p>
        <CopyButton value={rawLine(record)} className="my-0 mr-0" />
        <RoundButton
          label={t("inspectorApps.logcat.closeDetail")}
          onClick={onClose}
          className="text-muted hover:text-ink size-11"
        >
          <Close className="size-[18px]" />
        </RoundButton>
      </div>
      <pre className="apps-well font-data text-ink max-h-40 overflow-auto p-3 text-xs break-words whitespace-pre-wrap select-text">
        {record.message}
      </pre>
    </section>
  );
}
