"use client";

import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";

import { commands } from "@/components/command-palette/registry";
import { Body, Fact, RowPicker, Rows } from "@/components/inspector/kit";
import { Row } from "@/components/phone/screen";
import {
  inspectorSections,
  SECTION_BAND,
} from "@/components/shell/shell-context";
import { Note } from "@/components/ui/states";
import {
  setEcoMode,
  setFpsLimit,
  useEcoSettings,
  useInBackground,
} from "@/hooks/use-eco";
import { showSuccessToast } from "@/lib/toast-utils";
import type { Device } from "@/types/device";
import { FPS_LIMITS } from "@/types/eco";

const NO_LIMIT = "none";

/**
 * The Live view section of a device (its frame rate limit, and whether eco
 * mode has it in the background now) and the eco mode palette command. The
 * setting itself is in Settings, with the other fleet defaults.
 */
export function EcoSurface() {
  const { t } = useTranslation();
  const settings = useEcoSettings();

  inspectorSections.useRegister(
    [
      {
        id: "eco.liveView",
        order: SECTION_BAND.ops + 50,
        title: t("eco.section.title"),
        summary: (device) => <LiveViewSummary device={device} t={t} />,
        render: (device) => <LiveViewBody device={device} t={t} />,
      },
    ],
    [t],
  );

  commands.useRegister(
    [
      {
        id: "system.ecoMode",
        group: "system",
        order: 45,
        title: settings.ecoMode ? t("eco.commands.off") : t("eco.commands.on"),
        keywords: ["background", "priority", "cpu", "battery", "power"],
        run: async (ctx) => {
          ctx.close();
          const on = !settings.ecoMode;
          await setEcoMode(on);
          showSuccessToast(
            on ? t("eco.commands.turnedOn") : t("eco.commands.turnedOff"),
          );
        },
      },
    ],
    [t, settings.ecoMode],
  );
  return null;
}

function LiveViewSummary({ device, t }: { device: Device; t: TFunction }) {
  const settings = useEcoSettings();
  const background = useInBackground(device.id);
  const limit = settings.fpsLimits[device.id];
  if (background && device.status === "running") {
    return <span>{t("eco.section.summaryBackground")}</span>;
  }
  return limit ? (
    <span>{t("eco.section.summaryLimit", { value: limit })}</span>
  ) : null;
}

function LiveViewBody({ device, t }: { device: Device; t: TFunction }) {
  const settings = useEcoSettings();
  const background = useInBackground(device.id);
  const limit = settings.fpsLimits[device.id];
  const label = t("eco.section.limit");

  return (
    <Body>
      <Rows>
        <Row label={label} description={t("eco.section.limitNote")}>
          <RowPicker
            label={label}
            value={limit ? String(limit) : NO_LIMIT}
            data
            onChange={(value) =>
              void setFpsLimit(
                device.id,
                value === NO_LIMIT ? null : Number(value),
              )
            }
            options={[
              { value: NO_LIMIT, label: t("eco.section.noLimit") },
              ...FPS_LIMITS.map((fps) => ({
                value: String(fps),
                label: t("eco.section.fps", { value: fps }),
              })),
            ]}
          />
        </Row>
        <Fact
          label={t("eco.section.priority")}
          value={
            background && device.status === "running"
              ? t("eco.section.background")
              : t("eco.section.normal")
          }
        />
      </Rows>
      {settings.ecoMode ? null : (
        <Note className="px-1">{t("eco.section.ecoOff")}</Note>
      )}
    </Body>
  );
}
