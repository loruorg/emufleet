"use client";

import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";

import type { KeyId } from "@/components/device-strip/model";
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
import type { IconProps } from "@/components/icons/mark";
import { rotationChannel } from "@/hooks/use-device-state";
import { messageOf } from "@/hooks/use-fleet";
import { showErrorToast } from "@/lib/toast-utils";
import type { Device } from "@/types/device";
import type { RotationState } from "@/types/sensors";

export interface DeviceKey {
  label: string;
  Icon: (props: IconProps) => React.ReactNode;
  run: () => void;
}

/** What each key of the strip is called and does. */
export function useDeviceKeys(
  device: Device,
  onShot: () => void,
): Record<KeyId, DeviceKey> {
  const { t } = useTranslation();

  const press = (key: string) => () => {
    void invoke("send_key", { deviceId: device.id, key }).catch(
      (error: unknown) =>
        showErrorToast(t("phone.device.keyFailed"), messageOf(error)),
    );
  };
  // On its side, and back. A quarter turn more would put a phone upside
  // down, where Android draws the picture sideways.
  const rotate = async () => {
    try {
      const { rotation } = await invoke<RotationState>("get_rotation", {
        deviceId: device.id,
      });
      const turned = await invoke<RotationState>("set_orientation", {
        deviceId: device.id,
        rotation: rotation === "portrait" ? "landscape" : "portrait",
      });
      rotationChannel.put(device.id, turned);
    } catch (error) {
      showErrorToast(t("phone.device.rotateFailed"), messageOf(error));
    }
  };

  return {
    power: { label: t("phone.keys.power"), Icon: Power, run: press("POWER") },
    volumeUp: {
      label: t("phone.keys.volumeUp"),
      Icon: VolumeUp,
      run: press("VOLUME_UP"),
    },
    volumeDown: {
      label: t("phone.keys.volumeDown"),
      Icon: VolumeDown,
      run: press("VOLUME_DOWN"),
    },
    rotate: {
      label: t("phone.keys.rotate"),
      Icon: Rotate,
      run: () => void rotate(),
    },
    screenshot: {
      label: t("phone.keys.screenshot"),
      Icon: Camera,
      run: onShot,
    },
    back: { label: t("phone.keys.back"), Icon: DeviceBack, run: press("BACK") },
    home: { label: t("phone.keys.home"), Icon: Home, run: press("HOME") },
    overview: {
      label: t("phone.keys.overview"),
      Icon: Overview,
      run: press("APP_SWITCH"),
    },
  };
}
