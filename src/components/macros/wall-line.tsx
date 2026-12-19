"use client";

import { useTranslation } from "react-i18next";

import { usePlay, useRecording } from "@/components/macros/store";

/**
 * One short line for a fleet wall tile: the macro a device plays with its
 * loop and step, or that it records. Nothing when it does neither.
 */
export function MacroLine({ deviceId }: { deviceId: string }) {
  const { t } = useTranslation();
  const play = usePlay(deviceId);
  const recording = useRecording(deviceId);
  if (recording) {
    return (
      <span className="text-ink shrink-0 text-xs">
        {t("macros.glass.recording")}
      </span>
    );
  }
  if (play?.state !== "playing") return null;
  return (
    <span
      className="font-data text-muted shrink-0 text-xs"
      title={t("macros.wall", {
        name: play.macroName,
        loop: play.loopIndex + 1,
        step: play.stepIndex + 1,
      })}
    >
      {play.loops === null
        ? `${play.loopIndex + 1} · `
        : `${play.loopIndex + 1}/${play.loops} · `}
      {`${play.stepIndex + 1}/${play.stepCount}`}
    </span>
  );
}
