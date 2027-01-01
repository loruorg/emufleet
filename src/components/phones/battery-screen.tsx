"use client";

import type { CSSProperties } from "react";
import { useTranslation } from "react-i18next";

import { Bolt } from "@/components/icons";
import { Choice, Toggle } from "@/components/phone/controls";
import { Group, Row, Screen } from "@/components/phone/screen";
import { change } from "@/components/phones/actions";
import { PhoneGuard } from "@/components/phones/phone-screen";
import { ReopenLine } from "@/components/phones/reopen-line";
import { PHONE_SCREENS } from "@/components/phones/screens";
import { useShell } from "@/components/shell/shell-context";
import type { Phone, PhoneBattery } from "@/types/phones";

const SOURCES: readonly PhoneBattery["plugged"][] = [
  "none",
  "ac",
  "usb",
  "wireless",
];

/** A full battery on a charger is full, one below it charges. */
function statusOf(
  plugged: PhoneBattery["plugged"],
  percent: number,
): PhoneBattery["status"] {
  if (plugged === "none") return "discharging";
  return percent >= 100 ? "full" : "charging";
}

export function BatteryScreen({ id }: { id: string }) {
  return (
    <PhoneGuard id={id}>{(phone) => <Battery phone={phone} />}</PhoneGuard>
  );
}

function Battery({ phone }: { phone: Phone }) {
  const { t } = useTranslation();
  const { push } = useShell();
  const { battery } = phone.device;
  const set = (plugged: PhoneBattery["plugged"], percent: number) =>
    change(phone, {
      battery: { plugged, percent, status: statusOf(plugged, percent) },
    });

  return (
    <Screen title={t("phones.battery.title")}>
      <div className="px-4 pb-6">
        <Cell
          percent={battery.percent}
          isCharging={battery.status === "charging"}
          onChange={(percent) => set(battery.plugged, percent)}
        />
      </div>
      <Group>
        <Choice
          label={t("phones.battery.source")}
          value={battery.plugged}
          choices={SOURCES.map((key) => ({
            key,
            label: t(`phones.battery.sources.${key}`),
          }))}
          onChange={(plugged) => set(plugged, battery.percent)}
        />
        <Toggle
          label={t("phones.battery.saver")}
          checked={battery.is_power_save}
          onChange={(is_power_save) =>
            change(phone, { battery: { is_power_save } })
          }
        />
        <Row
          label={t("phones.battery.more")}
          onPress={() =>
            push(PHONE_SCREENS.group, { id: phone.id, group: "battery" })
          }
        />
      </Group>
      <ReopenLine phone={phone} />
    </Screen>
  );
}

/** The battery is its own slider: drag the charge. */
function Cell({
  percent,
  isCharging,
  onChange,
}: {
  percent: number;
  isCharging: boolean;
  onChange: (percent: number) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="flex items-center gap-1.5">
      <div
        className="battery-cell bg-raised relative h-28 min-w-0 flex-1 overflow-hidden"
        style={{ "--level": percent / 100 } as CSSProperties}
      >
        <span aria-hidden="true" className="battery-fill bg-ink" />
        {/* Ink on the empty part, ground on the full one. */}
        {(["empty", "full"] as const).map((half) => (
          <span
            key={half}
            aria-hidden="true"
            data-half={half}
            className="battery-text font-data pointer-events-none absolute inset-0 flex items-center justify-center gap-2 text-[2.5rem] leading-none"
          >
            {isCharging ? <Bolt className="size-8" /> : null}
            {percent}%
          </span>
        ))}
        <input
          type="range"
          min={0}
          max={100}
          value={percent}
          aria-label={t("phones.battery.title")}
          aria-valuetext={t(
            isCharging ? "phones.battery.charging" : "phones.battery.level",
            { percent },
          )}
          onChange={(event) => onChange(Number(event.target.value))}
          className="battery-range absolute inset-0 size-full"
        />
      </div>
      <span
        aria-hidden="true"
        className="bg-raised h-10 w-1.5 shrink-0 rounded-r-full"
      />
    </div>
  );
}
