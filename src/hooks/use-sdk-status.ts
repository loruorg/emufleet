"use client";

import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";

import type { SdkStatus } from "@/types/sdk";

export function useSdkStatus() {
  const [status, setStatus] = useState<SdkStatus | null>(null);
  const [loading, setLoading] = useState(true);

  const refresh = useCallback(async () => {
    try {
      const next = await invoke<SdkStatus>("sdk_status");
      setStatus(next);
    } catch (err) {
      console.error("sdk_status failed", err);
      setStatus({
        sdk_path: null,
        has_tools: false,
        has_emulator: false,
        has_adb: false,
        ready: false,
        missing: ["emulator", "platform-tools (adb)"],
        managed_path: "",
      });
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  return { status, loading, refresh };
}
