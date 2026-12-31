"use client";

import dynamic from "next/dynamic";
import { useTheme } from "next-themes";
import { Component, useCallback, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { STEP_SCREEN } from "@/components/create/flow";

import { BatchDock } from "@/components/fleet/batch-dock";
import { barrierScore } from "@/components/fleet-strip/barriers";
import { Back, Forward, Play, Stop } from "@/components/icons";
import { openSetup } from "@/components/onboarding/store";
import {
  Group,
  Pill,
  RoundButton,
  Row,
  Screen,
} from "@/components/phone/screen";
import { SetupCard, useSetupNeed } from "@/components/phone/setup-card";
import { StatusDot } from "@/components/phone/status-dot";
import { useShell } from "@/components/shell/shell-context";
import { useFleetStreams } from "@/hooks/use-device-stream";
import {
  retryFleet,
  useBootReports,
  useDevices,
  useFleetHealth,
  useFleetLoading,
} from "@/hooks/use-devices";
import {
  useDeviceActions,
  useDevicePresets,
  useFleetAnnouncer,
} from "@/hooks/use-fleet";
import { useMotionReduced } from "@/hooks/use-motion-preference";
import { usePaused, usePausedIds } from "@/hooks/use-paused";
import { useWindowVisible } from "@/hooks/use-window-visible";
import { androidName } from "@/lib/android";
import { isMacPlatform, serialFor } from "@/lib/format";
import { shownStatus } from "@/lib/paused";
import { openFleetWindow } from "@/lib/windows";
import type { Device, DevicePreset } from "@/types/device";

const FleetStage = dynamic(
  () => import("@/components/phone/stage/fleet-stage"),
  {
    ssr: false,
    loading: () => null,
  },
);

/**
 * The fleet tab's root. The stage holds the devices as objects; the card
 * under it names the one in front and carries its one main action; the list
 * reaches every device in a tap. The stage is for looking and choosing, the
 * list is the accessible, scannable path to the same places.
 */
export function FleetHome() {
  const { t } = useTranslation();
  const {
    sdk,
    refresh,
    selectedId,
    selectedIds,
    select,
    setSelection,
    openDevice,
    show,
    tab,
    stack,
    push,
    setPane,
  } = useShell();
  const devices = useDevices();
  const bootStatus = useBootReports();
  const pausedIds = usePausedIds();
  const loading = useFleetLoading();
  const health = useFleetHealth();
  const presets = useDevicePresets();
  const actions = useDeviceActions(refresh);
  const announcement = useFleetAnnouncer(devices);
  const [selecting, setSelecting] = useState(false);
  const reduced = useMotionReduced();
  const { resolvedTheme } = useTheme();
  const visible = useWindowVisible() && tab === "fleet" && stack.length === 0;
  useFleetStreams(devices, selectedId);

  const index = Math.max(
    0,
    devices.findIndex((device) => device.id === selectedId),
  );
  const current: Device | undefined = devices[index];

  // The first-run layer covers this tab while the tools are missing. After
  // "Look around" the card below is the way back to it.
  const need = useSetupNeed();

  // With nothing selected the stage shows the first device in front, but does
  // not select it: "Clear selection" stays cleared.
  const onIndex = useCallback(
    (next: number) => {
      const device = devices[next];
      if (device) select(device.id);
    },
    [devices, select],
  );

  const running = devices.filter(
    (device) => device.status === "running",
  ).length;
  const subtitle = loading
    ? t("phone.fleet.reading")
    : t("phone.fleet.summary", { count: devices.length, running });

  // A row opens its device; in select mode, or with Cmd, Ctrl or Shift held,
  // it adds the device to the selection or takes it out.
  const onRow = (device: Device, event: React.MouseEvent) => {
    if (selecting || event.metaKey || event.ctrlKey || event.shiftKey) {
      select(device.id, { additive: true });
      return;
    }
    openDevice(device.id);
  };

  // Arrow keys move the carousel while the stage has focus.
  const onStageKey = (event: React.KeyboardEvent) => {
    const step =
      event.key === "ArrowLeft"
        ? -1
        : event.key === "ArrowRight"
          ? 1
          : event.key === "Home"
            ? -index
            : event.key === "End"
              ? devices.length - 1 - index
              : 0;
    if (event.key === "Enter" && current) {
      event.preventDefault();
      openDevice(current.id);
      return;
    }
    if (step === 0) return;
    event.preventDefault();
    onIndex(Math.max(0, Math.min(devices.length - 1, index + step)));
  };

  const selectedDevices = useMemo(() => {
    const byId = new Map(devices.map((device) => [device.id, device]));
    return selectedIds.flatMap((id) => {
      const device = byId.get(id);
      return device ? [device] : [];
    });
  }, [devices, selectedIds]);

  return (
    <>
      <Screen
        title={t("phone.fleet.title")}
        subtitle={subtitle}
        actions={
          devices.length > 1 ? (
            <Pill
              tone="ghost"
              size="sm"
              aria-pressed={selecting}
              aria-label={selecting ? t("fleet.done") : t("fleet.selectLabel")}
              onClick={() => setSelecting((value) => !value)}
            >
              {selecting ? t("fleet.done") : t("fleet.select")}
            </Pill>
          ) : null
        }
      >
        <p className="sr-only" aria-live="polite">
          {announcement}
        </p>

        {need && need.kind !== "finish" ? <SetupCard need={need} /> : null}

        {health.error || health.warning ? (
          <Group title={t("phone.fleet.problem")}>
            {health.error ? (
              <Row
                label={t("phone.fleet.unreadable")}
                description={health.error}
                onPress={() => void retryFleet()}
                detail={t("phone.retry")}
              />
            ) : null}
            {health.warning ? (
              <Row
                label={t("phone.fleet.warning")}
                description={health.warning}
                onPress={() => void retryFleet()}
                detail={t("phone.retry")}
              />
            ) : null}
          </Group>
        ) : null}

        <div
          className="relative mx-4 overflow-hidden"
          style={{
            height:
              devices.length > 0
                ? "clamp(17rem, 44vh, 24rem)"
                : "clamp(11rem, 28vh, 15rem)",
            borderRadius: "var(--radius-card)",
          }}
          tabIndex={devices.length > 0 ? 0 : undefined}
          onKeyDown={onStageKey}
          role="group"
          aria-roledescription={t("phone.stage.role")}
          aria-label={
            current
              ? t("phone.stage.label", { name: current.display_name })
              : t("phone.stage.empty")
          }
        >
          <StageBoundary>
            <FleetStage
              devices={devices}
              presets={presets}
              bootStatus={bootStatus}
              index={index}
              onIndex={onIndex}
              onOpen={(device) => openDevice(device.id)}
              visible={visible}
              dark={resolvedTheme !== "light"}
              reduced={reduced}
            />
          </StageBoundary>
          {index > 0 ? (
            <RoundButton
              label={t("phone.stage.previous")}
              onClick={() => onIndex(index - 1)}
              className="bg-ground absolute top-1/2 left-2 -translate-y-1/2"
            >
              <Back className="size-5" />
            </RoundButton>
          ) : null}
          {index < devices.length - 1 ? (
            <RoundButton
              label={t("phone.stage.next")}
              onClick={() => onIndex(index + 1)}
              className="bg-ground absolute top-1/2 right-2 -translate-y-1/2"
            >
              <Forward className="size-5" />
            </RoundButton>
          ) : null}
        </div>

        {current ? (
          <FrontCard
            device={current}
            preset={presets[current.preset_id]}
            passed={barrierScore(
              bootStatus[current.id] ?? null,
              current.status,
            )}
            busy={actions.busy.has(current.id)}
            onStart={() => void actions.start(current)}
            onStop={() => void actions.stop(current)}
            onOpen={() => openDevice(current.id)}
          />
        ) : loading || health.error || need?.kind === "tools" ? null : (
          <div className="px-5 pt-5 pb-8 text-center">
            <p className="font-display text-ink text-lg uppercase">
              {t("phone.fleet.emptyTitle")}
            </p>
            <p className="text-muted mx-auto mt-2 max-w-[32ch] text-sm text-pretty">
              {t("phone.fleet.emptyBody")}
            </p>
            <div className="mt-5 flex flex-col items-center gap-2">
              <Pill
                tone="solid"
                size="lg"
                onClick={() => openSetup({ for: "emulator", start: true })}
              >
                <Play className="size-5" />
                {t("phone.fleet.startFirst")}
              </Pill>
              <Pill
                tone="ghost"
                onClick={() => show("create", STEP_SCREEN.form)}
              >
                {t("phone.fleet.chooseModel")}
              </Pill>
            </div>
          </div>
        )}

        {devices.length > 0 ? (
          <Group
            title={t("phone.fleet.all")}
            footer={
              selecting
                ? null
                : t("fleet.toggleHint", { key: isMacPlatform() ? "⌘" : "Ctrl" })
            }
          >
            {devices.map((device) => (
              <Row
                key={device.id}
                checked={
                  selecting || selectedIds.length > 1
                    ? selectedIds.includes(device.id)
                    : undefined
                }
                icon={
                  <StatusDot
                    status={shownStatus(
                      device.status,
                      pausedIds.has(device.id),
                    )}
                    progress={
                      barrierScore(
                        bootStatus[device.id] ?? null,
                        device.status,
                      ) / 4
                    }
                  />
                }
                label={device.display_name}
                description={`${androidName(device.api_level)} · ${t(`common.status.${shownStatus(device.status, pausedIds.has(device.id))}`)}`}
                detail={
                  device.status === "stopped" ? null : serialFor(device.port)
                }
                onPress={(event) => onRow(device, event)}
              />
            ))}
          </Group>
        ) : null}

        {devices.length > 0 ? (
          <Group title={t("fleet.more")}>
            <Row
              label={t("fleet.wall")}
              description={t("fleet.wallNote")}
              detail={String(devices.length)}
              onPress={() => push("wall")}
            />
            <Row
              label={t("fleet.syncGroups")}
              description={t("fleet.syncNote")}
              onPress={() => push("sync-groups")}
            />
            <Row
              label={t("windows.fleetRow")}
              description={t("windows.fleetRowNote")}
              onPress={() => void openFleetWindow()}
            />
          </Group>
        ) : null}
        {sdk?.ready ? (
          <Group>
            <Row
              label={t("fleet.images")}
              description={t("fleet.imagesNote")}
              onPress={() => setPane("images")}
            />
          </Group>
        ) : null}
        {selecting || selectedDevices.length > 1 ? (
          // Room for the dock, so the last row scrolls clear of it.
          <div aria-hidden="true" className="h-28" />
        ) : null}
      </Screen>
      {selecting || selectedDevices.length > 1 ? (
        <BatchDock
          devices={selectedDevices}
          all={devices}
          focusedId={selectedId}
          onSelectAll={() => setSelection(devices.map((device) => device.id))}
          onClear={() => {
            setSelection([]);
            setSelecting(false);
          }}
        />
      ) : null}
    </>
  );
}

/** The device in front: its name, state and the one action that matters now. */
function FrontCard({
  device,
  preset,
  passed,
  busy,
  onStart,
  onStop,
  onOpen,
}: {
  device: Device;
  preset: DevicePreset | undefined;
  passed: number;
  busy: boolean;
  onStart: () => void;
  onStop: () => void;
  onOpen: () => void;
}) {
  const { t } = useTranslation();
  const shown = shownStatus(device.status, usePaused(device.id));
  const stopped = device.status === "stopped" || device.status === "error";
  const state =
    device.status === "booting"
      ? t("phone.fleet.booting", { passed })
      : t(`common.status.${shown}`);

  return (
    <div className="px-5 pt-4 pb-6">
      <div className="flex items-start gap-3">
        <div className="min-w-0 flex-1">
          <h3
            key={device.id}
            className="tick-in font-display text-ink truncate text-[1.375rem] leading-7 uppercase"
          >
            {device.display_name}
          </h3>
          <p className="text-muted mt-1 flex items-center gap-2 text-sm">
            <StatusDot status={shown} progress={passed / 4} />
            <span>{state}</span>
            <span aria-hidden="true">·</span>
            <span>{androidName(device.api_level)}</span>
          </p>
          {preset ? (
            <p
              key={preset.id}
              className="tick-in font-data text-muted mt-1 text-xs"
            >
              {screenLine(preset, t)}
            </p>
          ) : null}
          {device.error_message ? (
            <p className="text-ink mt-2 text-xs leading-relaxed">
              {device.error_message}
            </p>
          ) : null}
        </div>
      </div>
      <div className="mt-4 flex gap-2">
        {stopped ? (
          <Pill
            tone="solid"
            size="lg"
            className="flex-1"
            onClick={onStart}
            disabled={busy}
          >
            <Play className="size-5" />
            {busy ? t("phone.fleet.starting") : t("phone.fleet.start")}
          </Pill>
        ) : (
          <>
            <Pill tone="solid" size="lg" className="flex-1" onClick={onOpen}>
              {t("phone.fleet.open")}
            </Pill>
            <Pill tone="soft" size="lg" onClick={onStop} disabled={busy}>
              <Stop className="size-5" />
              {busy ? t("phone.fleet.stopping") : t("phone.fleet.stop")}
            </Pill>
          </>
        )}
        {stopped ? (
          <Pill tone="soft" size="lg" onClick={onOpen}>
            {t("phone.fleet.details")}
          </Pill>
        ) : null}
      </div>
    </div>
  );
}

/** The screen as data: `6.3″ · 1280×2856 · 495 dpi`. */
function screenLine(
  preset: DevicePreset,
  t: ReturnType<typeof useTranslation>["t"],
): string {
  const inches =
    Math.sqrt(preset.width ** 2 + preset.height ** 2) /
    Math.max(1, preset.density);
  return t("phone.stage.dimension", {
    inches,
    width: preset.width,
    height: preset.height,
    density: preset.density,
  });
}

/**
 * Holds the 3D stage. Without WebGL (some Linux webviews have none) the stage
 * throws; this keeps the failure to the stage and draws a flat slab outline
 * in its place, so the card and the list under it keep working.
 */
class StageBoundary extends Component<
  { children: React.ReactNode },
  { failed: boolean }
> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  render() {
    if (!this.state.failed) return this.props.children;
    return (
      <svg
        viewBox="0 0 120 200"
        className="text-faint absolute inset-0 m-auto h-3/4"
        aria-hidden="true"
      >
        <rect
          x="22"
          y="10"
          width="76"
          height="160"
          rx="12"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.5"
          strokeDasharray="4 3"
        />
        <path
          d="M22 190h76M22 186v8M98 186v8"
          stroke="currentColor"
          strokeWidth="1"
        />
      </svg>
    );
  }
}
