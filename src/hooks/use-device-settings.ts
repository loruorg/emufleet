"use client";

/**
 * One device's settings, running or stopped.
 *
 * A running device answers `get_device_settings`: the observed locale,
 * timezone, root, clipboard and writable-system state. A stopped device
 * answers `stored_device_settings`: what it starts with next time and the
 * exact flags. A device that is starting or stopping has neither for a moment,
 * and the gate says so.
 */

import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";

import type { Device, DeviceStatus } from "@/types/device";
import type { DeviceSettings, StoredSettings } from "@/types/devsettings";

export type DeviceSettingsView =
  | { kind: "live"; settings: DeviceSettings }
  | { kind: "stored"; stored: StoredSettings };

/** Which read a device status allows. Pure. */
export function settingsReach(
  status: DeviceStatus,
): DeviceSettingsView["kind"] | "busy" {
  if (status === "running") return "live";
  if (status === "stopped" || status === "error") return "stored";
  return "busy";
}

async function read(
  id: string,
  kind: DeviceSettingsView["kind"],
): Promise<DeviceSettingsView> {
  if (kind === "live") {
    return {
      kind,
      settings: await invoke<DeviceSettings>("get_device_settings", { id }),
    };
  }
  return {
    kind,
    stored: await invoke<StoredSettings>("stored_device_settings", { id }),
  };
}

export type SettingsGate = "ready" | "busy" | "loading" | "failed";

export interface DeviceSettingsResource {
  view: DeviceSettingsView | null;
  loading: boolean;
  /** The backend's own sentence. Shown verbatim; it names what failed. */
  error: string | null;
  gate: SettingsGate;
  refresh: () => Promise<void>;
  /** Fold a fresh sub-state into a live view after a write. */
  patch: (next: Partial<DeviceSettings>) => void;
}

export function useDeviceSettings(device: Device): DeviceSettingsResource {
  const id = device.id;
  const reach = settingsReach(device.status);
  const key = `${id}|${reach}`;
  const [view, setView] = useState<DeviceSettingsView | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [readFor, setReadFor] = useState(key);

  // A new device or a new state drops the previous answer during the render
  // that changed it: a stopped device must not show a live reading.
  if (readFor !== key) {
    setReadFor(key);
    setView(null);
    setError(null);
  }

  const load = useCallback(
    async (isLive: () => boolean) => {
      if (reach === "busy") return;
      setLoading(true);
      setError(null);
      try {
        const next = await read(id, reach);
        if (isLive()) setView(next);
      } catch (reason) {
        if (isLive()) setError(String(reason));
      } finally {
        if (isLive()) setLoading(false);
      }
    },
    [id, reach],
  );

  useEffect(() => {
    let live = true;
    void load(() => live);
    return () => {
      live = false;
    };
  }, [load]);

  const refresh = useCallback(() => load(() => true), [load]);

  const patch = useCallback((next: Partial<DeviceSettings>) => {
    setView((prev) =>
      prev?.kind === "live"
        ? { kind: "live", settings: { ...prev.settings, ...next } }
        : prev,
    );
  }, []);

  let gate: SettingsGate = "ready";
  if (reach === "busy") gate = "busy";
  else if (error) gate = "failed";
  else if (!view) gate = "loading";

  return { view, loading, error, gate, refresh, patch };
}
