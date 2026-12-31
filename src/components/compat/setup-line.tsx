"use client";

import { useTranslation } from "react-i18next";

import { setupFraction } from "@/components/onboarding/apps-progress";
import { openSetup, useLayerState } from "@/components/onboarding/store";
import { Pill } from "@/components/phone/screen";
import { Meter } from "@/components/ui/states";
import {
  useCompatApp,
  useCompatApps,
  useCompatStatus,
} from "@/hooks/use-compat";
import { formatPercent } from "@/lib/format";

/** On the Apps tab while the Android files come, or when they did not. */
export function SetupLine() {
  const { t } = useTranslation();
  const status = useCompatStatus();
  const setup = status?.setup;
  // Android is ready, and one app waits for more.
  const waiting = useCompatApps().find((app) => app.settingUp);
  const layer = useLayerState();
  const next = useCompatApp(layer.appId);
  if (layer.opened) return null;

  if (setup?.state === "running") {
    const share = setupFraction(setup);
    const label = setup.offline
      ? t("compat.setup.offline")
      : next
        ? t("compat.setup.opens", { name: next.name })
        : status?.ready && waiting
          ? t("compat.setup.needs", { name: waiting.name })
          : t("compat.setup.running");
    return (
      <div className="px-4 pb-5">
        <button
          type="button"
          onClick={() => openSetup()}
          className="group-row inset-group flex w-full flex-col gap-2.5 px-4 py-3 text-left"
          data-pressable
        >
          <span className="flex items-baseline justify-between gap-3">
            <span className="text-ink min-w-0 text-base break-words">
              {label}
            </span>
            <span className="font-data text-muted text-xs">
              {formatPercent(share)}
            </span>
          </span>
          <Meter value={share} label={label} />
        </button>
      </div>
    );
  }
  if (setup?.state === "failed" && setup.failure.kind !== "cancelled") {
    return (
      <div className="px-4 pb-5">
        <div
          role="status"
          className="inset-group flex items-center gap-3 py-2 pr-2 pl-4"
        >
          <span className="text-ink min-w-0 flex-1 text-base">
            {t("compat.setup.failed")}
          </span>
          <Pill size="sm" onClick={() => openSetup()}>
            {t("compat.setup.fix")}
          </Pill>
        </div>
      </div>
    );
  }
  return null;
}
