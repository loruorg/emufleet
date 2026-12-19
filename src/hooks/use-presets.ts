"use client";

import { useCallback, useEffect, useState } from "react";

import { invokeList } from "@/lib/ipc";
import type { DevicePreset } from "@/types/device";

/** The Tauri command that serves the catalog. Named in the error state. */
export const PRESETS_COMMAND = "list_device_presets";

export interface PresetsState {
  presets: DevicePreset[];
  /** True until the first answer lands, so a cold start never reads empty. */
  loading: boolean;
  /** The failure text, verbatim from the backend. Never swallowed. */
  error: string | null;
  reload: () => void;
}

/**
 * The 360-entry device catalog.
 *
 * `loading` starts TRUE. The surface this feeds used to destructure the array
 * and drop the flag, so the first frame of a cold start rendered an empty
 * catalog — a lie the user reads as "there are no devices". The three states
 * are distinct here and every caller has to handle all three.
 */
export function usePresets(): PresetsState {
  const [presets, setPresets] = useState<DevicePreset[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);

  const reload = useCallback(() => setAttempt((value) => value + 1), []);

  useEffect(() => {
    // `attempt` is read purely so it counts as an input: its value IS the
    // retry, and dropping it from the dependency array makes `reload` dead.
    void attempt;
    let live = true;
    setLoading(true);
    setError(null);

    invokeList<DevicePreset>(PRESETS_COMMAND)
      .then((rows) => {
        if (!live) return;
        setPresets(rows);
        setError(null);
      })
      .catch((cause: unknown) => {
        if (!live) return;
        // A production build strips console.error, which is how a failed
        // catalog used to render as an empty one. Keep the text.
        setPresets([]);
        setError(String(cause));
      })
      .finally(() => {
        if (live) setLoading(false);
      });

    return () => {
      live = false;
    };
  }, [attempt]);

  return { presets, loading, error, reload };
}
