"use client";

import { useMemo } from "react";
import { useTranslation } from "react-i18next";

import { useDeviceKeys } from "@/components/device-strip/keys";
import { KEY_GROUPS } from "@/components/device-strip/model";
import { DeviceStrip } from "@/components/device-strip/strip";
import { barrierMask, barrierScore } from "@/components/fleet-strip/barriers";
import { DeviceFolderGroup } from "@/components/folder/device-folder";
import { Icon, type IconName } from "@/components/icons";
import { DeviceMenu } from "@/components/phone/device-menu";
import { LiveDevice } from "@/components/phone/live-device";
import { PowerButton } from "@/components/phone/power-button";
import { Group, Row, Screen } from "@/components/phone/screen";
import { StatusDot } from "@/components/phone/status-dot";
import {
  type InspectorSectionEntry,
  inspectorSections,
  SECTION_BAND,
  useShell,
} from "@/components/shell/shell-context";
import { SurfaceBoundary } from "@/components/shell/surface-boundary";
import { useBootReport, useDevice } from "@/hooks/use-devices";
import { useDeviceActions, useDevicePresets } from "@/hooks/use-fleet";
import { usePaused } from "@/hooks/use-paused";
import { useWindowVisible } from "@/hooks/use-window-visible";
import { androidName } from "@/lib/android";
import { serialFor } from "@/lib/format";
import { shownStatus } from "@/lib/paused";
import type { Device } from "@/types/device";

/** A mark for each built-in section; a section without one shows none. */
const SECTION_ICON: Record<string, IconName> = {
  "boot.ladder": "power",
  "device.identity": "fleet",
  "device.hardware": "settings",
  "device.disk": "disk",
  "images.systemImage": "image",
  "state.battery": "battery",
  "state.network": "network",
  "routes.route": "connect",
  "state.cellular": "bolt",
  "state.sensors": "sensors",
  "state.location": "location",
  "ops.snapshots": "snapshot",
  "ops.instances": "fleet",
  "ops.clone": "clone",
  "ops.capture": "camera",
  "apps.packages": "package",
  "apps.files": "download",
  "logs.logcat": "logcat",
  "apps.shell": "terminal",
  "settings.device": "settings",
  "settings.properties": "settings",
  "settings.ports": "network",
  "settings.launch": "play",
};

/** Section bands, in reading order, as they group on the device screen. */
const BANDS: { key: keyof typeof SECTION_BAND; from: number; to: number }[] = [
  { key: "identity", from: SECTION_BAND.identity, to: SECTION_BAND.state },
  { key: "state", from: SECTION_BAND.state, to: SECTION_BAND.ops },
  { key: "ops", from: SECTION_BAND.ops, to: SECTION_BAND.contents },
  { key: "contents", from: SECTION_BAND.contents, to: SECTION_BAND.advanced },
  {
    key: "advanced",
    from: SECTION_BAND.advanced,
    to: Number.POSITIVE_INFINITY,
  },
];

/**
 * One device, held. The live screen arrives tilted and settles flat, as if
 * picked up; taps and typing on it reach the device. Under it, the hardware
 * keys, then every control surface for this device as a list that drills in.
 */
export function DeviceScreen({ id }: { id: string }) {
  const { t } = useTranslation();
  const { refresh, push, stack } = useShell();
  const windowVisible = useWindowVisible();
  const device = useDevice(id);
  const event = useBootReport(id);
  const presets = useDevicePresets();
  const actions = useDeviceActions(refresh);
  const sections = inspectorSections.useEntries();
  const paused = usePaused(id);

  const grouped = useMemo(() => {
    if (!device) return [];
    const visible = sections.filter(
      (section) =>
        (section.order ?? 100) >= SECTION_BAND.identity &&
        (section.visible?.(device) ?? true),
    );
    return BANDS.map((band) => ({
      key: band.key,
      rows: visible.filter((section) => {
        const order = section.order ?? 100;
        return order >= band.from && order < band.to;
      }),
    })).filter((band) => band.rows.length > 0);
  }, [sections, device]);

  if (!device) {
    return (
      <Screen title={t("phone.device.gone")} compact>
        <p className="text-muted px-5 py-6 text-sm">
          {t("phone.device.goneBody")}
        </p>
      </Screen>
    );
  }

  // The row summaries poll the device (battery, network, location, route).
  // They mount only while this screen is the one on top and the window is
  // shown, so a covered or hidden screen polls nothing.
  const top = stack.at(-1);
  const onTop =
    windowVisible && top?.screen === "device" && top.params.id === device.id;
  const passed = barrierScore(event, device.status);
  const busy = actions.busy.has(device.id);
  const status: string = device.status;
  const stopping = status === "stopping";
  const live =
    status === "running" || status === "booting" || status === "not_responding";

  return (
    <Screen
      title={device.display_name}
      subtitle={
        <span className="flex items-center gap-2">
          <StatusDot
            status={shownStatus(status, paused)}
            progress={passed / 4}
          />
          {status === "booting"
            ? t("phone.fleet.booting", { passed })
            : t(`common.status.${shownStatus(status, paused)}`)}
          <span aria-hidden="true">·</span>
          {androidName(device.api_level)}
          {live || stopping ? (
            <>
              <span aria-hidden="true">·</span>
              <span className="font-data text-xs">
                {serialFor(device.port)}
              </span>
            </>
          ) : null}
        </span>
      }
      actions={
        <>
          <PowerButton device={device} actions={actions} />
          <DeviceMenu device={device} actions={actions} />
        </>
      }
    >
      <LiveDevice
        device={device}
        preset={presets[device.preset_id]}
        ladder={barrierMask(event, device.status)}
        busy={busy}
        onStart={() => void actions.start(device)}
      >
        <Keys device={device} onShot={() => void actions.screenshot(device)} />
      </LiveDevice>

      <DeviceFolderGroup deviceId={device.id} />

      {grouped.map((band) => (
        <Group key={band.key} title={t(`phone.bands.${band.key}`)}>
          {band.rows.map((section) => (
            <SectionRow
              key={section.id}
              section={section}
              device={device}
              summary={onTop}
              onOpen={() =>
                push("section", { device: device.id, section: section.id })
              }
            />
          ))}
        </Group>
      ))}
    </Screen>
  );
}

/** The keys under the screen, in the same strip as in the device's window. */
function Keys({ device, onShot }: { device: Device; onShot: () => void }) {
  const keys = useDeviceKeys(device, onShot);
  return (
    <DeviceStrip
      axis="x"
      keys={keys}
      groups={KEY_GROUPS}
      disabled={device.status !== "running"}
    />
  );
}

function SectionRow({
  section,
  device,
  summary,
  onOpen,
}: {
  section: InspectorSectionEntry;
  device: Device;
  /** Render the live summary, which may poll the device. */
  summary: boolean;
  onOpen: () => void;
}) {
  return (
    <Row
      icon={
        SECTION_ICON[section.id] ? (
          <Icon name={SECTION_ICON[section.id]} className="size-5" />
        ) : undefined
      }
      label={section.title}
      onPress={onOpen}
      detail={
        summary && section.summary ? (
          <SurfaceBoundary label={section.title} resetKey={device.id} compact>
            {section.summary(device)}
          </SurfaceBoundary>
        ) : null
      }
    />
  );
}

/** One section of a device, on its own screen. */
export function SectionScreen({
  deviceId,
  sectionId,
}: {
  deviceId: string;
  sectionId: string;
}) {
  const { t } = useTranslation();
  const sections = inspectorSections.useEntries();
  const device = useDevice(deviceId);
  const section =
    sections.find((candidate) => candidate.id === sectionId) ?? null;

  if (!device || !section) {
    return (
      <Screen title={t("phone.device.gone")} compact>
        <p className="text-muted px-5 py-6 text-sm">
          {t("phone.device.goneBody")}
        </p>
      </Screen>
    );
  }

  return (
    <Screen title={section.title} subtitle={device.display_name}>
      <div className="px-4 pb-6">
        <div className="inset-group p-4">
          <SurfaceBoundary label={section.title} resetKey={device.id}>
            {section.render(device)}
          </SurfaceBoundary>
        </div>
      </div>
    </Screen>
  );
}
