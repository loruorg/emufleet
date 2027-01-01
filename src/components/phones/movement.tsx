"use client";

import { useTranslation } from "react-i18next";

import { Pause, Play, Stop } from "@/components/icons";
import { Choice } from "@/components/phone/controls";
import { Group, Pill, RoundButton } from "@/components/phone/screen";
import { attempt } from "@/components/phones/actions";
import { Segmented } from "@/components/settings/primitives";
import { Meter } from "@/components/ui/states";
import { steerMovement } from "@/hooks/use-phones";
import { formatElapsed } from "@/lib/format";
import type { Phone, PhoneMovement } from "@/types/phones";

/** Meters per second. */
export const PACES = { walk: 1.4, bike: 5, car: 14 } as const;
export type Pace = keyof typeof PACES;

const PACE_ORDER: readonly Pace[] = ["walk", "bike", "car"];
const SPEEDS = ["0.5", "1", "2", "5", "10"] as const;

/** The next press on the map says where the phone goes. */
export function WayBar({
  pace,
  onPace,
  onCancel,
}: {
  pace: Pace;
  onPace: (pace: Pace) => void;
  onCancel: () => void;
}) {
  const { t } = useTranslation();
  return (
    <Group>
      <div className="flex flex-col gap-3 p-4">
        <div className="flex items-center justify-between gap-3">
          <p role="status" className="text-ink text-base font-medium">
            {t("phones.place.press")}
          </p>
          <Pill size="sm" onClick={onCancel}>
            {t("common.buttons.cancel")}
          </Pill>
        </div>
        <Segmented
          label={t("phones.place.pace")}
          value={pace}
          options={PACE_ORDER.map((value) => ({
            value,
            label: t(`phones.place.paces.${value}`),
          }))}
          onChange={(next) => onPace(next)}
          layoutId="phone-pace"
        />
      </div>
    </Group>
  );
}

/** The phone is on its way: hold it, end it, or make it faster. */
export function MovementBar({
  phone,
  movement,
  onOverview,
}: {
  phone: Phone;
  movement: PhoneMovement;
  onOverview: () => void;
}) {
  const { t } = useTranslation();
  const playing = movement.state === "playing";
  const steer = (action: "play" | "pause" | "stop", speed: number | null) =>
    void attempt(phone.name, () =>
      steerMovement({ id: phone.id, action, speed }),
    );
  const label = t(playing ? "phones.place.pause" : "phones.place.resume");
  const name =
    movement.name ??
    movement.file?.split(/[\\/]/).at(-1) ??
    t("phones.place.way");

  return (
    <Group>
      <div className="flex items-center gap-3 px-4 pt-3.5 pb-2">
        <button
          type="button"
          aria-label={label}
          title={label}
          onClick={() => steer(playing ? "pause" : "play", null)}
          className="pill bg-ink text-ground hover:bg-signal grid size-12 shrink-0 place-items-center rounded-full"
        >
          {playing ? <Pause className="size-6" /> : <Play className="size-6" />}
        </button>
        <button
          type="button"
          onClick={onOverview}
          aria-label={t("phones.place.whole", { name })}
          title={t("phones.place.whole", { name })}
          className="flex min-h-12 min-w-0 flex-1 flex-col justify-center gap-2 rounded-sm text-left"
        >
          <span className="flex items-baseline justify-between gap-3">
            <span className="text-ink min-w-0 truncate text-base leading-5">
              {name}
            </span>
            <span className="font-data text-muted shrink-0 text-xs">
              {t("phones.place.progress", {
                done: formatElapsed(movement.elapsed * 1000),
                total: formatElapsed(movement.total * 1000),
              })}
            </span>
          </span>
          <Meter
            value={movement.total > 0 ? movement.elapsed / movement.total : 0}
            label={name}
          />
        </button>
        <RoundButton
          label={t("phones.place.stop")}
          className="bg-raised hover:bg-raised-hover size-11"
          onClick={() => steer("stop", null)}
        >
          <Stop className="size-5" />
        </RoundButton>
      </div>
      <Choice
        label={t("phones.place.speed")}
        value={String(movement.speed)}
        missing={`${movement.speed}×`}
        choices={SPEEDS.map((speed) => ({ key: speed, label: `${speed}×` }))}
        onChange={(speed) => steer(playing ? "play" : "pause", Number(speed))}
      />
    </Group>
  );
}
