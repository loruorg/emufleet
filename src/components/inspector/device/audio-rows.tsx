"use client";

import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { useEffect, useState } from "react";

import { Row, Switch } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import { isActiveStatus } from "@/lib/device-status";
import type { Device } from "@/types/device";

interface Audio {
  sound: boolean;
  microphone: boolean;
}

/**
 * Sound and microphone of one device. Each switch saves at once and applies
 * at the next start. Sound off starts the emulator with `-no-audio`, which
 * also closes the microphone.
 */
export function AudioRows({ device, t }: { device: Device; t: TFunction }) {
  const { refresh } = useShell();
  const [audio, setAudio] = useState<Audio>({
    sound: device.sound,
    microphone: device.microphone,
  });
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setAudio({ sound: device.sound, microphone: device.microphone });
  }, [device.sound, device.microphone]);

  const save = async (next: Audio) => {
    const previous = audio;
    setAudio(next);
    setError(null);
    try {
      await invoke<Device>("set_device_audio", { id: device.id, ...next });
      await refresh();
    } catch (err) {
      setAudio(previous);
      setError(String(err));
    }
  };

  const describe = (on: boolean) => {
    const state = on
      ? t("deviceInspector.hardware.on")
      : t("deviceInspector.hardware.off");
    return isActiveStatus(device.status)
      ? t("deviceInspector.hardware.nextStart", { state })
      : state;
  };

  return (
    <>
      <Row
        label={t("deviceInspector.hardware.sound")}
        description={error ?? describe(audio.sound)}
      >
        <Switch
          checked={audio.sound}
          onChange={(sound) => void save({ ...audio, sound })}
          label={t("deviceInspector.hardware.sound")}
        />
      </Row>
      <Row
        label={t("deviceInspector.hardware.microphone")}
        description={
          audio.sound
            ? describe(audio.microphone)
            : t("deviceInspector.hardware.microphoneNeedsSound")
        }
      >
        <Switch
          checked={audio.sound && audio.microphone}
          onChange={(microphone) => void save({ ...audio, microphone })}
          disabled={!audio.sound}
          label={t("deviceInspector.hardware.microphone")}
        />
      </Row>
    </>
  );
}
