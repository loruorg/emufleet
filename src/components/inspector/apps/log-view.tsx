"use client";

/**
 * The log itself.
 *
 * Level is carried by FORM, never by hue: an error's letter is set solid, ink
 * on a filled disc, and its message in the heavier weight; a warning's letter
 * sits in an open ring; info is plain ink; debug and verbose step down to the
 * muted value. A crash is marked by a rounded bar down the left of every line
 * in the block. It is impossible to scroll past and it makes no noise.
 *
 * Two shapes. `dense` is one 20px line (level, tag, message) for the section
 * card. The full screen is two lines per record, time, pid and tag above the
 * message, because a phone-width log cannot carry five columns on one line.
 * With wrap on, the full screen shows up to three lines of each message. A
 * press on a message opens its detail, where the whole line can be read and
 * copied.
 *
 * Nothing here animates per row: five thousand entrances a second is a
 * strobe. The motion lives in the rate trace beside the list.
 */

import type { TFunction } from "i18next";
import { useCallback } from "react";

import { VirtualList } from "@/components/inspector/apps/virtual-list";
import { cn } from "@/lib/utils";
import type { CrashEvent, LogLevel, LogRecord } from "@/types/logs";
import { levelLetter } from "@/types/logs";

/** One line per record, for the section card. */
const LOG_ROW = 20;
/** Two lines per record, for the full screen. */
export const LOG_ROW_FULL = 40;
/** The full screen with wrap on: the head line and up to three message lines. */
const LOG_ROW_WRAP = 72;

type Weight = "loud" | "raised" | "plain" | "quiet";

function weightOf(level: LogLevel | null): Weight {
  if (level === null || typeof level === "object") return "quiet";
  switch (level) {
    case "error":
    case "fatal":
      return "loud";
    case "warn":
      return "raised";
    case "info":
      return "plain";
    default:
      return "quiet";
  }
}

/** Seq ranges that belong to a recognised crash block. */
export function crashRanges(crashes: CrashEvent[]): [number, number][] {
  return crashes.map((crash) => [crash.first_seq, crash.last_seq]);
}

function inCrash(ranges: [number, number][], seq: number): boolean {
  for (const [from, to] of ranges) {
    if (seq >= from && seq <= to) return true;
  }
  return false;
}

export interface LogViewProps {
  records: LogRecord[];
  ranges: [number, number][];
  height: number;
  follow: boolean;
  onFollowChange: (follow: boolean) => void;
  /** One line per record, without time and pid: for the section card. */
  dense?: boolean;
  onPickTag?: (tag: string) => void;
  /** Jump to a row. Pass a fresh object to jump again to the same one. */
  scrollTo?: { index: number } | null;
  /** Rows the view dropped off its front, so a held position stays put. */
  headDropped?: number;
  /** Show up to three lines of each message. Full screen only. */
  wrap?: boolean;
  /** The `seq` of the record whose detail is open. */
  selected?: number | null;
  /** Open a record's detail. */
  onSelect?: (record: LogRecord) => void;
  className?: string;
  t: TFunction;
}

export function LogView({
  records,
  ranges,
  height,
  follow,
  onFollowChange,
  dense = false,
  onPickTag,
  scrollTo = null,
  headDropped = 0,
  wrap = false,
  selected = null,
  onSelect,
  className,
  t,
}: LogViewProps) {
  const wrapped = wrap && !dense;
  const renderRow = useCallback(
    (index: number) => {
      const record = records[index];
      if (!record) return null;
      return (
        <LogRow
          key={record.seq}
          record={record}
          crash={inCrash(ranges, record.seq)}
          dense={dense}
          wrap={wrapped}
          selected={selected === record.seq}
          onPickTag={onPickTag}
          onSelect={onSelect}
          t={t}
        />
      );
    },
    [records, ranges, dense, wrapped, selected, onPickTag, onSelect, t],
  );

  return (
    <VirtualList
      ariaLabel={t("inspectorApps.logcat.title")}
      className={cn("apps-well py-1", className)}
      role="log"
      count={records.length}
      rowHeight={dense ? LOG_ROW : wrapped ? LOG_ROW_WRAP : LOG_ROW_FULL}
      height={height}
      overscan={10}
      follow={follow}
      onFollowChange={onFollowChange}
      headDropped={headDropped}
      scrollTo={scrollTo}
      renderRow={renderRow}
    />
  );
}

function LevelMark({ level }: { level: LogLevel | null }) {
  if (level === null) return <span className="w-4 shrink-0" />;
  const weight = weightOf(level);
  return (
    <span
      aria-hidden="true"
      className={cn(
        "grid size-4 shrink-0 place-items-center text-[0.625rem] leading-none",
        weight === "loud" && "text-ink font-bold",
        weight === "raised" && "text-ink font-semibold",
        weight === "plain" && "text-muted",
        weight === "quiet" && "text-faint",
      )}
    >
      {levelLetter(level)}
    </span>
  );
}

function LogRow({
  record,
  crash,
  dense,
  wrap,
  selected,
  onPickTag,
  onSelect,
  t,
}: {
  record: LogRecord;
  crash: boolean;
  dense: boolean;
  wrap: boolean;
  selected: boolean;
  onPickTag?: (tag: string) => void;
  onSelect?: (record: LogRecord) => void;
  t: TFunction;
}) {
  const weight = weightOf(record.level);
  const structural = record.kind !== "entry";
  const messageClass = cn(
    "min-w-0 flex-1 text-left",
    wrap ? "line-clamp-3 break-words whitespace-pre-wrap" : "truncate",
    selected && "underline decoration-1 underline-offset-2",
    structural
      ? "text-muted"
      : weight === "loud"
        ? "text-ink font-semibold"
        : weight === "quiet"
          ? "text-muted"
          : "text-ink",
  );
  const title = record.truncated
    ? `${record.message} · ${t("inspectorApps.logcat.truncated")}`
    : record.message;

  const tag =
    record.tag && !structural ? (
      onPickTag ? (
        <button
          type="button"
          onClick={() => onPickTag(record.tag ?? "")}
          title={record.tag}
          className={cn(
            "text-muted hover:text-ink shrink-0 cursor-pointer truncate text-left outline-none",
            dense ? "w-[5.5rem]" : "max-w-[60%]",
          )}
        >
          {record.tag}
        </button>
      ) : (
        <span
          className={cn(
            "text-muted shrink-0 truncate",
            dense ? "w-[5.5rem]" : "max-w-[60%]",
          )}
          title={record.tag}
        >
          {record.tag}
        </span>
      )
    ) : null;

  const message = onSelect ? (
    <button
      type="button"
      onClick={() => onSelect(record)}
      aria-pressed={selected}
      aria-label={t("inspectorApps.logcat.showLine", {
        line: record.message.slice(0, 80),
      })}
      className={cn(messageClass, "cursor-pointer outline-none")}
    >
      {record.message}
    </button>
  ) : (
    <span className={messageClass}>{record.message}</span>
  );

  return (
    <div
      className="font-data relative pr-3 text-xs"
      style={{
        height: dense ? LOG_ROW : wrap ? LOG_ROW_WRAP : LOG_ROW_FULL,
        paddingLeft: crash ? 14 : 10,
      }}
      data-crash={crash ? "true" : undefined}
      data-seq={record.seq}
      title={title}
    >
      {crash ? (
        <span
          aria-hidden="true"
          className="bg-ink absolute top-0.5 bottom-0.5 left-1 w-[3px] rounded-full"
        />
      ) : null}

      {dense ? (
        <div className="flex h-full items-center gap-2">
          {structural ? null : <LevelMark level={record.level} />}
          {tag}
          {message}
        </div>
      ) : (
        <div
          className={cn(
            "flex h-full flex-col",
            wrap ? "justify-start pt-1" : "justify-center",
          )}
        >
          <div className="text-faint flex min-w-0 items-center gap-2 text-label leading-4">
            {record.timestamp ? (
              <span className="shrink-0">{record.timestamp}</span>
            ) : null}
            {record.pid !== null ? (
              <span className="shrink-0">{record.pid}</span>
            ) : null}
            {tag}
          </div>
          <div
            className={cn(
              "flex min-w-0 gap-2 leading-4",
              wrap ? "items-start" : "items-center",
            )}
          >
            {structural ? null : <LevelMark level={record.level} />}
            {message}
          </div>
        </div>
      )}
    </div>
  );
}
