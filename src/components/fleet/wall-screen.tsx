"use client";

import { useTranslation } from "react-i18next";

import { WallGrid } from "@/components/fleet/wall-grid";
import { NewWindow } from "@/components/icons";
import { RoundButton, Screen } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import { MAX_WALL_STREAMS } from "@/hooks/stream-plan";
import { useDevices } from "@/hooks/use-devices";
import { openFleetWindow } from "@/lib/windows";

/**
 * Every device at once, as a grid of live tiles. The stream plan captures the
 * running devices at the tile rate while this screen is on top. A tile opens
 * its device; with Cmd, Ctrl or Shift held it adds the device to the
 * selection, which the palette's batch commands act on. The header button
 * opens the same wall in its own window.
 */
export function WallScreen() {
  const { t } = useTranslation();
  const devices = useDevices();
  const { select, selectedIds, push } = useShell();
  const running = devices.filter((device) => device.status === "running");

  return (
    <Screen
      title={t("fleet.wall")}
      subtitle={
        running.length > MAX_WALL_STREAMS
          ? t("fleet.wallLimit", { count: MAX_WALL_STREAMS })
          : undefined
      }
      actions={
        <RoundButton
          label={t("windows.openFleet")}
          onClick={() => void openFleetWindow()}
        >
          <NewWindow className="size-5" />
        </RoundButton>
      }
    >
      {devices.length === 0 ? (
        <p className="text-muted px-5 text-sm">{t("fleet.wallEmpty")}</p>
      ) : (
        <WallGrid
          devices={devices}
          selectedIds={selectedIds}
          onPress={(device, event) => {
            if (event.metaKey || event.ctrlKey || event.shiftKey) {
              select(device.id, { additive: true });
              return;
            }
            select(device.id);
            push("device", { id: device.id });
          }}
        />
      )}
    </Screen>
  );
}
