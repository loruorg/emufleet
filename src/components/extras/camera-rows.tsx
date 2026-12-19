"use client";

import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { useEffect, useState } from "react";

import { Caption, RowPicker, Rows } from "@/components/inspector/kit";
import { Row } from "@/components/phone/screen";
import { Note } from "@/components/ui/states";
import { messageOf } from "@/hooks/use-fleet";
import {
  type CameraChoice,
  cameraChoices,
  sourceKey,
} from "@/lib/camera-choices";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import type { Device } from "@/types/device";
import type { CameraSource, Cameras, Facing, Webcam } from "@/types/extras";

/** The host webcams, asked once per window: the emulator opens each to name it. */
let webcamsOnce: Promise<Webcam[]> | null = null;
function readWebcams(): Promise<Webcam[]> {
  webcamsOnce ??= invoke<Webcam[] | null>("list_webcams")
    .then((list) => list ?? [])
    .catch(() => {
      webcamsOnce = null;
      return [];
    });
  return webcamsOnce;
}

function choiceLabel(choice: CameraChoice, t: TFunction): string {
  switch (choice.source.kind) {
    case "emulated":
      return t("extras.camera.emulated");
    case "virtualScene":
      return t("extras.camera.virtualScene");
    case "none":
      return t("extras.camera.none");
    case "webcam":
      return t("extras.camera.webcam", {
        name: choice.name ?? choice.source.id,
      });
  }
}

/**
 * The front and back camera of a device, in the hardware section. A change
 * is written to the AVD at once and applies at the next start, which the
 * section says.
 */
export function CameraRows({ device, t }: { device: Device; t: TFunction }) {
  const [cameras, setCameras] = useState<Cameras | null>(null);
  const [webcams, setWebcams] = useState<Webcam[]>([]);
  const [failed, setFailed] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let live = true;
    void invoke<Cameras | null>("device_cameras", { id: device.id })
      .then((read) => {
        if (live) setCameras(read);
      })
      .catch((failure) => {
        if (live) setFailed(messageOf(failure));
      });
    void readWebcams().then((list) => {
      if (live) setWebcams(list);
    });
    return () => {
      live = false;
    };
  }, [device.id]);

  const change = async (facing: Facing, source: CameraSource) => {
    if (!cameras) return;
    const next = { ...cameras, [facing]: source };
    setBusy(true);
    try {
      const saved = await invoke<Cameras>("set_device_cameras", {
        id: device.id,
        cameras: next,
      });
      setCameras(saved ?? next);
      showSuccessToast(t("extras.camera.saved", { name: device.display_name }));
    } catch (failure) {
      showErrorToast(t("extras.camera.failed"), messageOf(failure));
    } finally {
      setBusy(false);
    }
  };

  if (failed) {
    return <Note>{t("extras.camera.readFailed")}</Note>;
  }
  if (!cameras) return null;

  return (
    <div className="flex flex-col gap-2">
      <Caption>{t("extras.camera.title")}</Caption>
      <Rows>
        {(["front", "back"] as const).map((facing) => {
          const choices = cameraChoices(facing, webcams, cameras[facing]);
          const label = t(`extras.camera.${facing}`);
          return (
            <Row key={facing} label={label}>
              <RowPicker
                label={label}
                value={sourceKey(cameras[facing])}
                disabled={busy}
                onChange={(key) => {
                  const choice = choices.find((item) => item.key === key);
                  if (choice) void change(facing, choice.source);
                }}
                options={choices.map((choice) => ({
                  value: choice.key,
                  label: choiceLabel(choice, t),
                }))}
              />
            </Row>
          );
        })}
      </Rows>
      <Note className="px-1">{t("extras.camera.nextStart")}</Note>
    </div>
  );
}
