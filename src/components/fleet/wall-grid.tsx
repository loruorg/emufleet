"use client";

import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";

import { MacroLine } from "@/components/macros/wall-line";
import { StatusDot } from "@/components/phone/status-dot";
import { PausedVeil } from "@/components/vmstate/paused-veil";
import { subscribePicture, useTileStream } from "@/hooks/use-device-stream";
import { useDevicePresets } from "@/hooks/use-fleet";
import { usePaused } from "@/hooks/use-paused";
import { shownStatus } from "@/lib/paused";
import { cn } from "@/lib/utils";
import type { Device, DevicePreset } from "@/types/device";

/**
 * Every device as a live tile, in a grid that fills its width. The caller
 * runs the streams and says what a press does.
 */
export function WallGrid({
  devices,
  selectedIds = [],
  large = false,
  onPress,
}: {
  devices: readonly Device[];
  selectedIds?: readonly string[];
  /** Wider tiles, for a window that has the room. */
  large?: boolean;
  onPress: (device: Device, event: React.MouseEvent) => void;
}) {
  const presets = useDevicePresets();
  return (
    <ul
      className={cn(
        "grid gap-x-3 gap-y-5 px-4 pb-6",
        large
          ? "grid-cols-[repeat(auto-fill,minmax(13rem,1fr))]"
          : "grid-cols-[repeat(auto-fill,minmax(9rem,1fr))]",
      )}
    >
      {devices.map((device) => (
        <li key={device.id}>
          <Tile
            device={device}
            preset={presets[device.preset_id]}
            selected={selectedIds.includes(device.id)}
            onPress={(event) => onPress(device, event)}
          />
        </li>
      ))}
    </ul>
  );
}

function Tile({
  device,
  preset,
  selected,
  onPress,
}: {
  device: Device;
  preset: DevicePreset | undefined;
  selected: boolean;
  onPress: (event: React.MouseEvent) => void;
}) {
  const { t } = useTranslation();
  const stream = useTileStream(device.id);
  const width = stream.width || preset?.width || 9;
  const height = stream.height || preset?.height || 19.5;
  const shown = shownStatus(device.status, usePaused(device.id));
  const status = t(`common.status.${shown}`);

  return (
    <button
      type="button"
      onClick={onPress}
      aria-pressed={selected}
      aria-label={t("fleet.tile", { name: device.display_name, status })}
      className="pill group flex w-full flex-col items-center gap-2 rounded-lg p-1 text-left"
    >
      <span
        className={cn(
          "tile-bezel block w-full rounded-[0.875rem] bg-(--night-panel) p-1",
          selected && "outline-ink outline-2 outline-offset-2",
        )}
      >
        <span
          className="relative block w-full overflow-hidden rounded-[0.625rem] bg-(--black)"
          style={{ aspectRatio: `${width} / ${height}` }}
        >
          {stream.hasPicture ? (
            <Picture deviceId={device.id} />
          ) : (
            // A device with no picture still has its glass, and says why.
            <span className="absolute inset-0 grid place-items-center px-2 text-center text-xs text-(--night-muted)">
              {status}
            </span>
          )}
          <PausedVeil device={device} compact />
        </span>
      </span>
      <span className="flex w-full min-w-0 items-center gap-1.5 px-1">
        <StatusDot status={shown} size={10} />
        <span className="text-ink min-w-0 flex-1 truncate text-xs">
          {device.display_name}
        </span>
        <MacroLine deviceId={device.id} />
      </span>
    </button>
  );
}

/** The latest frame, drawn on a canvas through a ref: no render per frame. */
function Picture({ deviceId }: { deviceId: string }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  useEffect(
    () =>
      subscribePicture(deviceId, ({ bitmap }) => {
        const element = canvas.current;
        if (!element) return;
        if (element.width !== bitmap.width) element.width = bitmap.width;
        if (element.height !== bitmap.height) element.height = bitmap.height;
        element.getContext("2d")?.drawImage(bitmap, 0, 0);
      }),
    [deviceId],
  );
  return (
    <canvas
      ref={canvas}
      className="absolute inset-0 size-full object-contain"
    />
  );
}
