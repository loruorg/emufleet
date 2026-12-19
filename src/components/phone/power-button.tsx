"use client";

import { useTranslation } from "react-i18next";

import { Play, Stop } from "@/components/icons";
import { PendingMark } from "@/components/motion/pending-mark";
import { RoundButton } from "@/components/phone/screen";
import type { DeviceActions } from "@/hooks/use-fleet";
import type { Device } from "@/types/device";

/** Start a stopped device or stop a live one, with a mark while it works. */
export function PowerButton({
  device,
  actions,
}: {
  device: Device;
  actions: DeviceActions;
}) {
  const { t } = useTranslation();
  const busy = actions.busy.has(device.id);
  const pending = actions.feedback.get(device.id)?.phase === "pending";
  const status: string = device.status;
  const stopping = status === "stopping";
  const live =
    status === "running" || status === "booting" || status === "not_responding";

  if (live || stopping) {
    return (
      <RoundButton
        label={t("phone.fleet.stop")}
        disabled={busy || stopping}
        onClick={() => void actions.stop(device)}
      >
        {pending || stopping ? (
          <PendingMark className="size-5" />
        ) : (
          <Stop className="size-5" />
        )}
      </RoundButton>
    );
  }
  return (
    <RoundButton
      label={t("phone.fleet.start")}
      disabled={busy}
      onClick={() => void actions.start(device)}
    >
      {pending ? (
        <PendingMark className="size-5" />
      ) : (
        <Play className="size-5" />
      )}
    </RoundButton>
  );
}
