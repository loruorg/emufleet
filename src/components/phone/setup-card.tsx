"use client";

import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { openSetup } from "@/components/onboarding/store";
import { Pill } from "@/components/phone/screen";
import { runProgress } from "@/components/phone/setup-model";
import { useSetupRun } from "@/components/phone/setup-run";
import { useShell } from "@/components/shell/shell-context";
import {
  startDownload,
  useDownloads,
  watchDownloads,
} from "@/hooks/download-store";
import { useDevices, useFleetLoading } from "@/hooks/use-devices";
import { formatElapsed, formatPercent } from "@/lib/format";
import type { MissingImage } from "@/types/sdk";

/** What the fleet still needs before its devices can run. */
export type SetupNeed =
  | { kind: "tools" }
  | { kind: "finish" }
  | { kind: "image"; missing: MissingImage[] }
  | null;

/**
 * The need the fleet tab shows. The tools come first; then an empty fleet,
 * which setup finishes after a run that stopped part way; then devices whose
 * system image is gone.
 */
export function useSetupNeed(): SetupNeed {
  const { sdk } = useShell();
  const devices = useDevices();
  const loading = useFleetLoading();
  const missing = useMissingImages(sdk?.ready ? sdk.sdk_path : null);
  if (!sdk) return null;
  if (!sdk.ready) return { kind: "tools" };
  if (!loading && devices.length === 0) return { kind: "finish" };
  if (missing.length > 0) return { kind: "image", missing };
  return null;
}

/** Devices whose image is gone, reread when devices or downloads change. */
function useMissingImages(sdkPath: string | null): MissingImage[] {
  const devices = useDevices();
  const [missing, setMissing] = useState<MissingImage[]>([]);
  const [serial, setSerial] = useState(0);
  const fleet = devices.map((device) => device.id).join(",");
  useEffect(
    () =>
      watchDownloads((kind) => {
        if (kind === "finished") setSerial((value) => value + 1);
      }),
    [],
  );
  useEffect(() => {
    void serial;
    void fleet;
    if (!sdkPath) {
      setMissing([]);
      return;
    }
    let live = true;
    invoke<MissingImage[]>("missing_device_images_cmd", { sdkPath })
      .then((rows) => {
        if (live) setMissing(rows);
      })
      .catch(() => {
        if (live) setMissing([]);
      });
    return () => {
      live = false;
    };
  }, [sdkPath, fleet, serial]);
  return missing;
}

/** Shown on the fleet tab while the fleet needs something to run. */
export function SetupCard({ need }: { need: NonNullable<SetupNeed> }) {
  const { t } = useTranslation();
  const { sdk } = useShell();
  const { byPackage } = useDownloads();

  if (need.kind === "image") {
    const first = need.missing[0];
    const job = byPackage[first.package];
    const running = job !== undefined && !job.terminal;
    return (
      <div className="inset-group mx-4 mb-4 p-4">
        <p className="font-display text-ink text-base uppercase">
          {t("setup.card.imageTitle")}
        </p>
        <p className="text-muted mt-1 text-sm text-pretty">
          {t("setup.card.imageBody", {
            count: need.missing.length,
            more: need.missing.length - 1,
            name: first.display_name,
          })}
        </p>
        <Pill
          tone="solid"
          className="mt-3"
          disabled={running || !sdk?.sdk_path}
          onClick={() => {
            for (const row of need.missing)
              void startDownload(row.package, sdk?.sdk_path ?? null);
          }}
        >
          {running ? t("setup.card.downloading") : t("setup.card.download")}
        </Pill>
      </div>
    );
  }

  return <SetupProgressCard />;
}

/**
 * Setup out of sight: while it runs, its share and time left, and Show to go
 * back to it; before it runs, the one button that starts it.
 */
function SetupProgressCard() {
  const { t } = useTranslation();
  const run = useSetupRun();
  const { byPackage } = useDownloads();
  const progress = runProgress(run, byPackage);
  const busy =
    run.phase === "running" ||
    run.phase === "cancelling" ||
    run.phase === "starting";

  if (!busy) {
    return (
      <div className="inset-group mx-4 mb-4 p-4">
        <p className="font-display text-ink text-base uppercase">
          {t("onboarding.card.idleTitle")}
        </p>
        <p className="text-muted mt-1 text-sm text-pretty">
          {t("onboarding.card.idleBody")}
        </p>
        <Pill
          tone="solid"
          className="mt-3"
          onClick={() => openSetup({ for: "emulator" })}
        >
          {t("onboarding.card.idleAction")}
        </Pill>
      </div>
    );
  }
  return (
    <button
      type="button"
      onClick={() => openSetup({ for: "emulator" })}
      className="inset-group pressable mx-4 mb-4 block w-[calc(100%-2rem)] p-4 text-left"
    >
      <span className="flex items-baseline justify-between gap-3">
        <span className="font-display text-ink text-base uppercase">
          {t("onboarding.card.running")}
        </span>
        <span className="text-ink text-sm">{t("onboarding.card.open")}</span>
      </span>
      <span className="font-data text-muted mt-1 block text-xs">
        {progress
          ? [
              formatPercent(progress.fraction).trim(),
              progress.eta !== null
                ? t("onboarding.left", { time: formatElapsed(progress.eta) })
                : null,
            ]
              .filter(Boolean)
              .join(" · ")
          : t(
              `onboarding.stage.${run.stage === "idle" ? "checking_host" : run.stage}`,
            )}
      </span>
      <span className="meter setup-card-meter" aria-hidden="true">
        <span
          className="meter-fill"
          style={{ transform: `scaleX(${progress?.fraction ?? 0})` }}
        />
      </span>
    </button>
  );
}
