"use client";

/**
 * The motion preference, with a preview of what it changes.
 *
 * The preview is the app's own push transition in miniature: a screen slides
 * over the one under it, which parks to the left and dims. Every choice plays
 * it once, so choosing "Reduced" shows the instant swap and choosing "Follow
 * system" shows the slide (unless the operating system itself asks for less
 * motion, which the row says). A tap on the preview plays it again. It is
 * never a loop: it moves only when asked.
 */

import { useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";

import { Note, Segmented, SettingRow } from "@/components/settings/primitives";
import {
  setMotionPreference,
  useMotionPreference,
  useMotionReduced,
} from "@/hooks/use-motion-preference";
import { cn } from "@/lib/utils";

const QUERY = "(prefers-reduced-motion: reduce)";

function subscribeSystem(listener: () => void): () => void {
  const query = window.matchMedia(QUERY);
  query.addEventListener("change", listener);
  return () => query.removeEventListener("change", listener);
}

/** Whether the operating system asks for reduced motion. */
function useSystemReduces(): boolean {
  return useSyncExternalStore(
    subscribeSystem,
    () => window.matchMedia(QUERY).matches,
    () => false,
  );
}

export function MotionPreferences() {
  const { t } = useTranslation();
  const preference = useMotionPreference();
  const reduced = useMotionReduced();
  const systemReduces = useSystemReduces();
  const [page, setPage] = useState(0);

  return (
    <SettingRow
      label={t("motion.preference")}
      value={
        reduced ? t("settings.motion.nowReduced") : t("settings.motion.nowFull")
      }
      note={
        <Note>
          {preference === "system" && systemReduces
            ? t("settings.motion.systemAsks")
            : t("motion.description")}
        </Note>
      }
    >
      <div className="flex items-center gap-3">
        <div className="min-w-0 flex-1">
          <Segmented
            label={t("motion.preference")}
            value={preference}
            onChange={(value) => {
              // The flip lands in the same commit as the new preference, so
              // the preview moves the way the app now will.
              setMotionPreference(value);
              setPage((current) => 1 - current);
            }}
            layoutId="emufleet-settings-motion"
            options={[
              { value: "system", label: t("motion.system") },
              { value: "reduced", label: t("motion.reduced") },
            ]}
          />
        </div>
        <MotionPreview
          page={page}
          reduced={reduced}
          onPlay={() => setPage((value) => 1 - value)}
          label={t("settings.motion.preview")}
        />
      </div>
    </SettingRow>
  );
}

/**
 * Two line-art screens in a frame. The one on top is the current page; the
 * other rests parked to the left (under) or off to the right (not yet pushed).
 * The resting state of each page is a plain transform, so nothing here is
 * hidden waiting for a frame.
 */
function MotionPreview({
  page,
  reduced,
  onPlay,
  label,
}: {
  page: number;
  reduced: boolean;
  onPlay: () => void;
  label: string;
}) {
  return (
    <button
      type="button"
      onClick={onPlay}
      aria-label={label}
      title={label}
      data-reduced={reduced}
      className="motion-preview pill bg-ground relative h-[52px] w-[84px] shrink-0 cursor-pointer overflow-hidden rounded-[12px] outline-none"
    >
      <span
        aria-hidden="true"
        className={cn(
          "motion-preview-page",
          page === 0 ? "" : "motion-preview-under",
        )}
      >
        <ListPage />
      </span>
      <span
        aria-hidden="true"
        className={cn(
          "motion-preview-page",
          page === 1 ? "" : "motion-preview-out",
        )}
      >
        <DevicePage />
      </span>
    </button>
  );
}

/** A list screen: a title and three rows with chevrons. */
function ListPage() {
  return (
    <svg
      viewBox="0 0 84 52"
      aria-hidden="true"
      className="size-full"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
    >
      <path d="M10 11h22" className="text-ink" />
      <path d="M10 22h48M10 31h40M10 40h44" />
      <path d="m71 20 2 2-2 2M71 29l2 2-2 2M71 38l2 2-2 2" />
    </svg>
  );
}

/** A device screen: a held phone and two lines of facts. */
function DevicePage() {
  return (
    <svg
      viewBox="0 0 84 52"
      aria-hidden="true"
      className="size-full"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <rect x="10" y="8" width="20" height="36" rx="4" className="text-ink" />
      <path d="M17 12h6" />
      <path d="M38 18h34M38 27h24M38 36h28" />
    </svg>
  );
}
