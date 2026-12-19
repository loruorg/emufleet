"use client";

import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import {
  Chip,
  GLASS,
  JoystickKeys,
  Ring,
  useControlLabel,
} from "@/components/keymap/markers";
import { cn } from "@/lib/utils";
import type { HintMode, KeymapProfile } from "@/types/keymap";

/** How long hints stay in fade mode before they go. */
const FADE_AFTER_MS = 3000;

/**
 * The keys of the controls in play, on top of the screen. `fade` shows them
 * for three seconds after the profile turns on; `hide` shows only the aim
 * note. The marks never take a click.
 */
export function KeyHints({
  profile,
  mode,
  aiming,
}: {
  profile: KeymapProfile;
  mode: HintMode;
  aiming: boolean;
}) {
  const { t } = useTranslation();
  const label = useControlLabel();
  const [fresh, setFresh] = useState(true);

  // biome-ignore lint/correctness/useExhaustiveDependencies: a new or saved profile shows its hints again.
  useEffect(() => {
    setFresh(true);
    if (mode !== "fade") return;
    const timer = window.setTimeout(() => setFresh(false), FADE_AFTER_MS);
    return () => window.clearTimeout(timer);
  }, [mode, profile.id, profile.updatedAt]);

  const shown = mode === "show" || (mode === "fade" && fresh);

  return (
    <div
      aria-hidden="true"
      data-keymap-hints
      className="pointer-events-none absolute inset-0 [container-type:size]"
    >
      <div
        className={cn(
          "absolute inset-0 transition-opacity duration-500 ease-out motion-reduce:transition-none",
          shown ? "opacity-100" : "opacity-0",
        )}
      >
        {profile.controls.map((control) => {
          if (control.kind === "joystick") {
            return (
              <div key={control.id}>
                <Ring x={control.x} y={control.y} radius={control.radius} />
                <JoystickKeys control={control} />
              </div>
            );
          }
          // The pointer is locked while aiming; the aim mark would sit still.
          if (control.kind === "aim" && aiming) return null;
          return (
            <Chip key={control.id} x={control.x} y={control.y}>
              {label(control)}
            </Chip>
          );
        })}
      </div>
      {aiming ? (
        <p
          className={cn(
            GLASS,
            "absolute top-3 left-1/2 -translate-x-1/2 rounded-full px-3 py-1.5 text-xs whitespace-nowrap",
          )}
        >
          {t("keymap.bar.aiming")}
        </p>
      ) : null}
    </div>
  );
}
