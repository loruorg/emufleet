"use client";

import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";

import { messageOf } from "@/hooks/use-fleet";
import type { SetupPreview } from "@/types/setup";

/**
 * What setup would download for `image`, and what would stop it now. Read
 * while `active` (no run going); `recheck` reads it again, after the user
 * fixed something.
 */
export function useSetupPreview(image: string | null, active: boolean) {
  const [preview, setPreview] = useState<SetupPreview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);
  const [serial, setSerial] = useState(0);

  useEffect(() => {
    void serial;
    if (!active) return;
    let current = true;
    setChecking(true);
    invoke<SetupPreview>("setup_preview_cmd", { image })
      .then((next) => {
        if (!current) return;
        setPreview(next);
        setError(null);
      })
      .catch((failure: unknown) => {
        if (current) setError(messageOf(failure));
      })
      .finally(() => {
        if (current) setChecking(false);
      });
    return () => {
      current = false;
    };
  }, [image, active, serial]);

  const recheck = useCallback(() => setSerial((value) => value + 1), []);
  return { preview, error, checking, recheck };
}
