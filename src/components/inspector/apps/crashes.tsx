"use client";

/**
 * Crashes, ranked without shouting.
 *
 * A `FATAL EXCEPTION` or an ANR is the one thing in a log that must not be
 * scrolled past, and the temptation is a banner. That would make the whole
 * screen shout on every run and stop meaning anything by the third one. So the
 * ranking is structural: a rounded bar down the row, the kind in the heavier
 * weight, a newest crash that rises into place, and a count on the device
 * screen's row that a closed section still shows.
 */

import type { TFunction } from "i18next";
import { useState } from "react";

import { Announce } from "@/components/inspector/apps/parts";
import { Pill } from "@/components/phone/screen";
import type { CrashEvent, IceboxSupport } from "@/types/logs";

export function CrashList({
  crashes,
  snapshot,
  following,
  onJump,
  t,
}: {
  crashes: CrashEvent[];
  snapshot: IceboxSupport | null;
  following: boolean;
  onJump?: (seq: number) => void;
  t: TFunction;
}) {
  const newest = crashes[0] ?? null;

  if (crashes.length === 0) {
    return (
      <div className="flex flex-col gap-1.5">
        <p className="text-muted text-sm text-pretty">
          {following
            ? t("inspectorApps.crashes.none")
            : t("inspectorApps.crashes.noneNotFollowing")}
        </p>
        <SnapshotNote snapshot={snapshot} t={t} />
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-3">
      <Announce
        message={
          newest
            ? t("inspectorApps.announce.crash", {
                device:
                  newest.process ?? t("inspectorApps.crashes.unknownProcess"),
                summary: newest.summary,
              })
            : null
        }
      />
      <ul className="flex flex-col gap-4">
        {crashes.map((crash) => (
          <CrashRow key={crash.id} crash={crash} onJump={onJump} t={t} />
        ))}
      </ul>
      <SnapshotNote snapshot={snapshot} t={t} />
    </div>
  );
}

function CrashRow({
  crash,
  onJump,
  t,
}: {
  crash: CrashEvent;
  onJump?: (seq: number) => void;
  t: TFunction;
}) {
  const [open, setOpen] = useState(false);

  return (
    <li className="sec-arrive relative pl-4">
      <span
        aria-hidden="true"
        className="bg-ink absolute top-0.5 bottom-0.5 left-0 w-[3px] rounded-full"
      />

      <div className="flex items-baseline gap-2">
        <span className="text-ink shrink-0 text-sm font-semibold">
          {t(`inspectorApps.crashes.kind.${crash.kind}`)}
        </span>
        <span className="font-data text-faint ml-auto shrink-0 text-xs">
          {crash.timestamp}
        </span>
      </div>
      <p
        className="font-data text-muted truncate text-xs"
        title={crash.process ?? undefined}
      >
        {crash.process ?? t("inspectorApps.crashes.unknownProcess")}
        {crash.pid !== null ? ` · ${crash.pid}` : ""}
      </p>

      <p
        className="text-ink mt-1 text-sm text-pretty break-words"
        title={crash.summary}
      >
        {crash.summary}
      </p>

      <div className="-ml-3.5 flex flex-wrap items-center">
        <Pill
          tone="ghost"
          size="sm"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
          className="text-muted hover:text-ink h-11"
        >
          {open
            ? t("inspectorApps.crashes.hide")
            : t("inspectorApps.crashes.show")}
        </Pill>
        {onJump ? (
          <Pill
            tone="ghost"
            size="sm"
            onClick={() => onJump(crash.first_seq)}
            className="text-muted hover:text-ink h-11"
          >
            {t("inspectorApps.crashes.jump")}
          </Pill>
        ) : null}
      </div>

      {open ? (
        <pre className="apps-well font-data text-muted max-h-64 overflow-auto p-3 text-xs whitespace-pre">
          {crash.lines.join("\n")}
          {crash.truncated ? `\n…` : ""}
        </pre>
      ) : null}
    </li>
  );
}

function SnapshotNote({
  snapshot,
  t,
}: {
  snapshot: IceboxSupport | null;
  t: TFunction;
}) {
  if (!snapshot) return null;
  const text =
    snapshot.state === "available"
      ? t("inspectorApps.crashes.snapshotAvailable")
      : snapshot.state === "read_only_conflict"
        ? t("inspectorApps.crashes.snapshotReadOnly")
        : snapshot.state === "unsupported"
          ? t("inspectorApps.crashes.snapshotUnsupported")
          : t("inspectorApps.crashes.snapshotUnknown", {
              reason: snapshot.reason,
            });
  return <p className="text-muted text-xs text-pretty">{text}</p>;
}
