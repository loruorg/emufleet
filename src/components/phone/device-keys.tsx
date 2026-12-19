"use client";

import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";

import {
  Camera,
  DeviceBack,
  Home,
  Overview,
  Power,
  Rotate,
  VolumeDown,
  VolumeUp,
} from "@/components/icons";
import { RoundButton } from "@/components/phone/screen";
import { rotationChannel } from "@/hooks/use-device-state";
import { messageOf } from "@/hooks/use-fleet";
import { showErrorToast } from "@/lib/toast-utils";
import { cn } from "@/lib/utils";
import type { Device } from "@/types/device";
import type { RotationState } from "@/types/sensors";

/** The hardware keys every phone has, and the two this app adds. */
export function DeviceKeys({
  device,
  onShot,
  className,
}: {
  device: Device;
  onShot: () => void;
  className?: string;
}) {
  const { t } = useTranslation();
  const running = device.status === "running";

  const press = (key: string) => {
    void invoke("send_key", { deviceId: device.id, key }).catch(
      (error: unknown) =>
        showErrorToast(t("phone.device.keyFailed"), messageOf(error)),
    );
  };
  const rotate = () => {
    void invoke<RotationState>("rotate_device", { deviceId: device.id })
      .then((state) => rotationChannel.put(device.id, state))
      .catch((error: unknown) =>
        showErrorToast(t("phone.device.rotateFailed"), messageOf(error)),
      );
  };

  const keys: { label: string; icon: React.ReactNode; run: () => void }[] = [
    {
      label: t("phone.keys.back"),
      icon: <DeviceBack className="size-5" />,
      run: () => press("BACK"),
    },
    {
      label: t("phone.keys.home"),
      icon: <Home className="size-5" />,
      run: () => press("HOME"),
    },
    {
      label: t("phone.keys.overview"),
      icon: <Overview className="size-5" />,
      run: () => press("APP_SWITCH"),
    },
    {
      label: t("phone.keys.rotate"),
      icon: <Rotate className="size-5" />,
      run: rotate,
    },
    {
      label: t("phone.keys.volumeDown"),
      icon: <VolumeDown className="size-5" />,
      run: () => press("VOLUME_DOWN"),
    },
    {
      label: t("phone.keys.volumeUp"),
      icon: <VolumeUp className="size-5" />,
      run: () => press("VOLUME_UP"),
    },
    {
      label: t("phone.keys.power"),
      icon: <Power className="size-5" />,
      run: () => press("POWER"),
    },
    {
      label: t("phone.keys.screenshot"),
      icon: <Camera className="size-5" />,
      run: onShot,
    },
  ];

  return (
    <div
      role="toolbar"
      aria-label={t("phone.keys.label")}
      className={cn("mx-4 mb-6 grid grid-cols-8 gap-1", className)}
    >
      {keys.map((key) => (
        <RoundButton
          key={key.label}
          label={key.label}
          disabled={!running}
          onClick={key.run}
          className="size-auto aspect-square w-full disabled:opacity-(--disabled)"
        >
          {key.icon}
        </RoundButton>
      ))}
    </div>
  );
}
