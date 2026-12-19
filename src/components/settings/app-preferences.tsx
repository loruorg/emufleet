"use client";

/**
 * The decisions this app makes before it calls the backend.
 *
 * Each one states where it takes effect, because half of them are launch-time
 * values and a preference that silently does nothing until the next start is
 * the same lie as a dead control. Where the backend can apply a value to the
 * fleet right now, the row offers exactly that and says how many devices it
 * would touch.
 */

import { invoke } from "@tauri-apps/api/core";
import { AnimatePresence, motion } from "motion/react";
import { useCallback, useState } from "react";
import { useTranslation } from "react-i18next";

import { EcoModeControl } from "@/components/eco/eco-setting";
import { Group, Switch } from "@/components/phone/screen";
import {
  Note,
  QuietAction,
  Segmented,
  SettingRow,
} from "@/components/settings/primitives";
import { askConfirm } from "@/components/shell/confirm";
import { useShell } from "@/components/shell/shell-context";
import { useDevices } from "@/hooks/use-devices";
import {
  type AppSettings,
  type DefaultBootMode,
  MAX_DOWNLOADS,
  resetAppSettings,
  setAppSetting,
  TILE_RATES,
  useAppSettings,
} from "@/hooks/use-settings";
import { DURATION, EASE, useReveal, useTransitionFor } from "@/lib/motion";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";

/** How new devices boot, how fast tiles refresh, how many installs run at once. */
export function FleetDefaultsGroup() {
  const { t } = useTranslation();
  const settings = useAppSettings();

  return (
    <Group title={t("settings.groups.fleet")}>
      <BootPolicyControl settings={settings} />
      <EmulatorWindowControl settings={settings} />
      <TileRateControl settings={settings} />
      <EcoModeControl />
      <DownloadsControl settings={settings} />
    </Group>
  );
}

/* -------------------------------------------------------------------------
 * The emulator's own window
 * ---------------------------------------------------------------------- */

/** Off by default: the device shows in this app. Takes effect at the next start. */
function EmulatorWindowControl({ settings }: { settings: AppSettings }) {
  const { t } = useTranslation();
  return (
    <SettingRow
      label={t("phone.prefs.emulatorWindow")}
      note={<Note>{t("phone.prefs.emulatorWindowNote")}</Note>}
    >
      <div>
        <Switch
          checked={settings.showEmulatorWindow}
          onChange={(next) => setAppSetting("showEmulatorWindow", next)}
          label={t("phone.prefs.emulatorWindow")}
        />
      </div>
    </SettingRow>
  );
}

/** Put every preference back. Its own group, at the end, out of the way. */
export function ResetGroup() {
  const { t } = useTranslation();
  return (
    <Group footer={t("settings.app.resetNote")}>
      <button
        type="button"
        data-pressable
        onClick={async () => {
          const confirmed = await askConfirm({
            title: t("settings.app.resetConfirmTitle"),
            body: t("settings.app.resetConfirmBody"),
            action: t("settings.app.resetAll"),
            destructive: true,
          });
          if (!confirmed) return;
          resetAppSettings();
          showSuccessToast(t("settings.app.resetDone"));
        }}
        className="group-row text-ink flex min-h-12 w-full cursor-pointer items-center justify-center px-4 text-base outline-none"
      >
        {t("settings.app.resetAll")}
      </button>
    </Group>
  );
}

/* -------------------------------------------------------------------------
 * Boot policy
 * ---------------------------------------------------------------------- */

function BootPolicyControl({ settings }: { settings: AppSettings }) {
  const { t } = useTranslation();
  const { refresh } = useShell();
  const devices = useDevices();
  const [busy, setBusy] = useState(false);

  // Quick Boot is refused on a read-only fan-out clone, and the emulator is
  // right to refuse it. Those devices are skipped rather than counted as
  // failures, so the result says what actually happened.
  const targets =
    settings.bootPolicy === "quickBoot"
      ? devices.filter((device) => !device.read_only)
      : devices;

  const applyToFleet = useCallback(async () => {
    setBusy(true);
    let done = 0;
    let failed = 0;
    for (const device of targets) {
      try {
        await invoke("set_boot_policy", {
          deviceId: device.id,
          policy: { mode: settings.bootPolicy },
        });
        done += 1;
      } catch {
        failed += 1;
      }
    }
    setBusy(false);
    if (failed > 0) showErrorToast(t("settings.app.applyFailed"));
    else showSuccessToast(t("settings.app.applied", { count: done }));
    await refresh();
  }, [targets, settings.bootPolicy, refresh, t]);

  return (
    <SettingRow
      label={t("settings.app.bootPolicy")}
      note={
        <SwappingNote
          id={settings.bootPolicy}
          text={
            settings.bootPolicy === "coldBoot"
              ? t("settings.app.bootColdNote")
              : t("settings.app.bootQuickNote")
          }
        />
      }
    >
      <Segmented<DefaultBootMode>
        label={t("settings.app.bootPolicy")}
        value={settings.bootPolicy}
        options={[
          { value: "coldBoot", label: t("settings.app.bootCold") },
          { value: "quickBoot", label: t("settings.app.bootQuick") },
        ]}
        onChange={(value) => setAppSetting("bootPolicy", value)}
        layoutId="emufleet-settings-boot"
      />
      {targets.length > 0 ? (
        <div>
          <QuietAction
            onClick={() => void applyToFleet()}
            disabled={busy}
            className="-ml-3.5"
          >
            {busy
              ? t("settings.state.applying")
              : t("settings.app.applyToFleet", { count: targets.length })}
          </QuietAction>
        </div>
      ) : null}
    </SettingRow>
  );
}

/* -------------------------------------------------------------------------
 * Tile frame rate
 * ---------------------------------------------------------------------- */

/**
 * The rate tiles on the fleet stage are captured at. Running tiles follow a
 * change at once; the open device keeps its own, higher rate.
 */
function TileRateControl({ settings }: { settings: AppSettings }) {
  const { t } = useTranslation();
  return (
    <SettingRow
      label={t("settings.app.tileRate")}
      value={<Cadence fps={settings.tileFps} />}
      note={<Note>{t("settings.app.tileRateNote")}</Note>}
    >
      <Segmented
        label={t("settings.app.tileRate")}
        value={String(settings.tileFps)}
        options={TILE_RATES.map((rate) => ({
          value: String(rate),
          label: String(rate),
        }))}
        onChange={(value) => setAppSetting("tileFps", Number(value))}
        layoutId="emufleet-settings-tilerate"
      />
    </SettingRow>
  );
}

/**
 * The chosen rate, made visible: one sweep per captured frame.
 *
 * This is the setting itself rather than an ornament: at 0.5 fps the bar
 * crawls and at 8 fps it snaps, which is exactly the difference the number
 * makes to a wall of tiles. It is a CSS loop on `transform`, so it pauses with
 * the Settings tab when another tab or a pushed screen covers it, and it holds
 * still and full under reduced motion.
 */
function Cadence({ fps }: { fps: number }) {
  const { t } = useTranslation();
  const period = 1 / Math.max(fps, 0.1);

  return (
    <span className="flex items-center gap-2">
      <span
        aria-hidden="true"
        className="bg-track relative block h-1 w-12 overflow-hidden rounded-full"
      >
        <span
          className="cadence-fill bg-ink absolute inset-0 block rounded-full"
          style={{ "--period": `${period}s` } as React.CSSProperties}
        />
      </span>
      <span>{t("settings.app.tileRateUnit", { value: fps })}</span>
    </span>
  );
}

/* -------------------------------------------------------------------------
 * Download concurrency
 * ---------------------------------------------------------------------- */

function DownloadsControl({ settings }: { settings: AppSettings }) {
  const { t } = useTranslation();
  const transition = useTransitionFor("layout");
  const lanes = Array.from({ length: settings.downloads }, (_, i) => i);

  return (
    <SettingRow
      label={t("settings.app.downloads")}
      value={
        // One lane per parallel install: the number, drawn.
        <span aria-hidden="true" className="flex h-3 items-end gap-[3px]">
          <AnimatePresence initial={false}>
            {lanes.map((lane) => (
              <motion.span
                key={lane}
                layout
                initial={{ scaleY: 0.25 }}
                animate={{ scaleY: 1 }}
                exit={{ scaleY: 0.25 }}
                transition={transition}
                className="bg-ink block h-3 w-[5px] origin-bottom rounded-full"
              />
            ))}
          </AnimatePresence>
        </span>
      }
      note={<Note>{t("settings.app.downloadsNote")}</Note>}
    >
      <Segmented
        label={t("settings.app.downloads")}
        value={String(settings.downloads)}
        options={Array.from({ length: MAX_DOWNLOADS }, (_, i) => ({
          value: String(i + 1),
          label: String(i + 1),
        }))}
        onChange={(value) => setAppSetting("downloads", Number(value))}
        layoutId="emufleet-settings-downloads"
      />
    </SettingRow>
  );
}

/* -------------------------------------------------------------------------
 * Shared
 * ---------------------------------------------------------------------- */

/**
 * A note that swaps when the value above it changes.
 *
 * It travels a few pixels and never fades from nothing, so the sentence is on
 * screen and readable at every frame, animation or no animation.
 */
function SwappingNote({ id, text }: { id: string; text: string }) {
  const reveal = useReveal({ y: 4 });
  return (
    <motion.p
      key={id}
      initial={reveal.initial}
      animate={reveal.animate}
      transition={{
        duration: DURATION.state,
        ease: [...EASE.out] as [number, number, number, number],
      }}
      className="text-muted text-xs text-pretty"
    >
      {text}
    </motion.p>
  );
}
