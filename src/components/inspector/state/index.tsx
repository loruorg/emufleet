"use client";

/**
 * The device-state inspector: battery, network, cellular, sensors, location.
 *
 * Five feature groups, five collapsible sections in one scrolling column, not
 * five tabbed panels and not a wall of forms. Each section's header carries a
 * live summary that is shown open OR closed, so the common case is reading the
 * column without opening anything at all, and the fixed one-shot actions live
 * in the command palette rather than as rows of buttons nobody needs on
 * screen.
 *
 * Mounted once from `@/components/surfaces`, like every other surface.
 */

import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";

import {
  BatteryBody,
  BatterySummary,
} from "@/components/inspector/state/battery";
import {
  CellularBody,
  CellularSummary,
} from "@/components/inspector/state/cellular";
import { useDeviceStateCommands } from "@/components/inspector/state/commands";
import {
  LocationBody,
  LocationSummary,
} from "@/components/inspector/state/location";
import {
  NetworkBody,
  NetworkSummary,
} from "@/components/inspector/state/network";
import {
  SensorsBody,
  SensorsSummary,
} from "@/components/inspector/state/sensors";
import {
  inspectorSections,
  SECTION_BAND,
} from "@/components/shell/shell-context";

export function DeviceStateSurface() {
  const { t } = useTranslation();
  useDeviceStateInspector(t);
  return null;
}

function useDeviceStateInspector(t: TFunction) {
  inspectorSections.useRegister(
    [
      {
        id: "state.battery",
        order: SECTION_BAND.state,
        title: t("deviceState.battery.title"),
        summary: (device) => <BatterySummary device={device} t={t} />,
        render: (device) => <BatteryBody device={device} t={t} />,
      },
      {
        id: "state.network",
        order: SECTION_BAND.state + 1,
        title: t("deviceState.network.title"),
        summary: (device) => <NetworkSummary device={device} t={t} />,
        render: (device) => <NetworkBody device={device} t={t} />,
      },
      {
        id: "state.cellular",
        order: SECTION_BAND.state + 2,
        title: t("deviceState.cellular.title"),
        summary: (device) => <CellularSummary device={device} t={t} />,
        render: (device) => <CellularBody device={device} t={t} />,
      },
      {
        id: "state.sensors",
        order: SECTION_BAND.state + 4,
        title: t("deviceState.sensors.title"),
        summary: (device) => <SensorsSummary device={device} t={t} />,
        render: (device) => <SensorsBody device={device} t={t} />,
      },
      {
        id: "state.location",
        order: SECTION_BAND.state + 3,
        title: t("deviceState.location.title"),
        summary: (device) => <LocationSummary device={device} t={t} />,
        render: (device) => <LocationBody device={device} t={t} />,
      },
    ],
    [t],
  );

  useDeviceStateCommands(t);
}
