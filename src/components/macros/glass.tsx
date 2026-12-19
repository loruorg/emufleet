"use client";

import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { Close, Stop } from "@/components/icons";
import { saveRecording } from "@/components/macros/actions";
import { formatMs } from "@/components/macros/model";
import { stopMacro, usePlay, useRecording } from "@/components/macros/store";
import { useMotionReduced } from "@/hooks/use-motion-preference";
import { cn } from "@/lib/utils";

/**
 * The macro state on the device screen: a recording with its clock, a
 * playback with its loop and step, or why a playback stopped. Each has one
 * control. The pill keeps pointer and key events to itself, so a press on it
 * is never sent to the device.
 */
export function MacroGlass({ deviceId }: { deviceId: string }) {
  const { t } = useTranslation();
  const recording = useRecording(deviceId);
  const play = usePlay(deviceId);
  const [dismissed, setDismissed] = useState<string | null>(null);

  const failed =
    play?.state === "failed" && dismissed !== `${play.runId}:${play.error}`
      ? play
      : null;
  const playing = play?.state === "playing" ? play : null;

  if (!recording && !playing && !failed) return null;

  return (
    <div
      role="toolbar"
      aria-label={t("macros.title")}
      className="pointer-events-none absolute inset-x-0 top-0 z-10 flex flex-col items-center gap-1.5 px-3 pt-3"
      onPointerDown={(event) => event.stopPropagation()}
      onPointerUp={(event) => event.stopPropagation()}
      onPointerMove={(event) => event.stopPropagation()}
      onKeyDown={(event) => event.stopPropagation()}
    >
      {recording ? (
        <RecordPill deviceId={deviceId} startedAt={recording.startedAt} />
      ) : null}
      {playing ? (
        <GlassPill>
          <span className="min-w-0 truncate">{playing.macroName}</span>
          <span className="font-data text-muted min-w-0 truncate text-xs">
            {playing.loops === null
              ? t("macros.glass.loopEndless", { loop: playing.loopIndex + 1 })
              : t("macros.glass.loop", {
                  loop: playing.loopIndex + 1,
                  loops: playing.loops,
                })}{" "}
            {t("macros.glass.step", {
              step: playing.stepIndex + 1,
              steps: playing.stepCount,
            })}
          </span>
          <PillButton
            label={t("macros.stop")}
            onClick={() => void stopMacro([deviceId], t("macros.errors.stop"))}
          >
            <Stop className="size-3.5" />
          </PillButton>
        </GlassPill>
      ) : null}
      {failed ? (
        <GlassPill>
          <span className="min-w-0 text-xs leading-4 text-pretty">
            {t("macros.glass.failed", {
              name: failed.macroName,
              error: failed.error ?? "",
            })}
          </span>
          <PillButton
            label={t("macros.dismiss")}
            onClick={() => setDismissed(`${failed.runId}:${failed.error}`)}
          >
            <Close className="size-3.5" />
          </PillButton>
        </GlassPill>
      ) : null}
    </div>
  );
}

function RecordPill({
  deviceId,
  startedAt,
}: {
  deviceId: string;
  startedAt: string;
}) {
  const { t } = useTranslation();
  const reduced = useMotionReduced();
  const elapsed = useElapsed(startedAt);
  return (
    <GlassPill>
      <span
        aria-hidden="true"
        className={cn(
          "bg-ink size-2 shrink-0 rounded-full",
          !reduced && "animate-pulse",
        )}
      />
      <span className="shrink-0 whitespace-nowrap">
        {t("macros.glass.recording")}
      </span>
      <span className="font-data text-muted shrink-0 text-xs">
        {formatClock(elapsed)}
      </span>
      <PillButton
        label={t("macros.record.stop")}
        solid
        onClick={() => void saveRecording(deviceId, t)}
      >
        <Stop className="size-3.5" />
      </PillButton>
    </GlassPill>
  );
}

function GlassPill({ children }: { children: React.ReactNode }) {
  return (
    <div
      role="status"
      className="bg-ground text-ink pointer-events-auto flex max-w-full min-w-0 items-center gap-2 rounded-full py-1 pr-1 pl-3 text-sm shadow-[0_8px_24px_-12px_var(--cast-far)]"
    >
      {children}
    </div>
  );
}

function PillButton({
  label,
  onClick,
  solid = false,
  children,
}: {
  label: string;
  onClick: () => void;
  solid?: boolean;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      onClick={onClick}
      className={cn(
        "pill grid size-8 shrink-0 place-items-center rounded-full",
        solid ? "bg-ink text-ground" : "text-ink hover:bg-raised",
      )}
    >
      {children}
    </button>
  );
}

/** Milliseconds since an RFC 3339 time, ticking each second. */
function useElapsed(startedAt: string): number {
  const started = Date.parse(startedAt);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, []);
  return Number.isFinite(started) ? Math.max(0, now - started) : 0;
}

function formatClock(ms: number): string {
  if (ms < 60_000) return `0:${String(Math.floor(ms / 1000)).padStart(2, "0")}`;
  return formatMs(ms);
}
