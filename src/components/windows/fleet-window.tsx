"use client";

import { useTranslation } from "react-i18next";

import { WallGrid } from "@/components/fleet/wall-grid";
import { MAX_WALL_STREAMS, wallStreams } from "@/hooks/stream-plan";
import { useStreams } from "@/hooks/use-device-stream";
import { useDevices, useFleetSync } from "@/hooks/use-devices";
import { usePlatformMark } from "@/hooks/use-platform-mark";
import { useAppSettings } from "@/hooks/use-settings";
import { useWindowVisible } from "@/hooks/use-window-visible";
import { openDeviceWindow } from "@/lib/windows";

/**
 * The wall in its own window: every device as a live tile, as large as the
 * window allows. A tile opens its device in a window of its own.
 */
export function FleetWindow() {
  usePlatformMark();
  useFleetSync();
  const { t } = useTranslation();
  const devices = useDevices();
  const { tileFps } = useAppSettings();
  const visible = useWindowVisible();
  const running = devices.filter((device) => device.status === "running");

  useStreams(visible ? wallStreams(devices, tileFps) : [], devices);

  return (
    <div className="bg-ground text-ink flex h-dvh w-full flex-col overflow-hidden">
      <div
        data-tauri-drag-region
        className="phone-status flex shrink-0 items-center gap-2"
      >
        <span data-tauri-drag-region className="text-ink text-sm">
          {t("windows.fleetTitle")}
        </span>
        <span
          data-tauri-drag-region
          className="text-muted min-w-0 flex-1 truncate text-xs"
        >
          {running.length > MAX_WALL_STREAMS
            ? t("fleet.wallLimit", { count: MAX_WALL_STREAMS })
            : null}
        </span>
      </div>
      <main className="min-h-0 flex-1 overflow-y-auto pt-2">
        {devices.length === 0 ? (
          <p className="text-muted px-5 text-sm">{t("windows.fleetEmpty")}</p>
        ) : (
          <WallGrid
            devices={devices}
            large
            onPress={(device) => void openDeviceWindow(device.id, false)}
          />
        )}
      </main>
    </div>
  );
}
