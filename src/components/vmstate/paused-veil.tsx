"use client";

import { useTranslation } from "react-i18next";

import { Pause, Play } from "@/components/icons";
import { PendingMark } from "@/components/motion/pending-mark";
import { resumeDevice, usePauseBusy, usePaused } from "@/hooks/use-paused";
import type { Device } from "@/types/device";

/**
 * A paused device's glass: the last frame stays, dimmed, with the pause mark
 * on it. On a device screen the mark is the Resume button. On a wall tile,
 * which is a button itself, it is only the mark. The veil comes up over
 * 150 ms, and at once under reduced motion (`.paused-veil` in
 * `src/styles/extras.css`).
 */
export function PausedVeil({
  device,
  compact = false,
}: {
  device: Device;
  /** A wall tile: the mark only. */
  compact?: boolean;
}) {
  const { t } = useTranslation();
  const paused = usePaused(device.id);
  const busy = usePauseBusy(device.id);
  if (!paused || device.status !== "running") return null;

  if (compact) {
    return (
      <span className="paused-veil absolute inset-0 grid place-items-center">
        <span className="grid size-9 place-items-center rounded-full bg-(--black) text-(--white)">
          <Pause className="size-4" />
        </span>
      </span>
    );
  }

  return (
    <div className="paused-veil absolute inset-0 flex flex-col items-center justify-center gap-3 px-6 text-center">
      <button
        type="button"
        onClick={() => void resumeDevice(device)}
        disabled={busy}
        aria-label={t("vmstate.resume")}
        className="pill bg-ink text-ground grid size-16 place-items-center rounded-full disabled:opacity-(--disabled)"
      >
        {busy ? (
          <PendingMark className="size-7" />
        ) : (
          <Play className="size-7" />
        )}
      </button>
      <p className="text-ink text-sm">{t("vmstate.pausedNote")}</p>
    </div>
  );
}
