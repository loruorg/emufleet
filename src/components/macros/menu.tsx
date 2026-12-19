"use client";

import { useState } from "react";
import { useTranslation } from "react-i18next";

import { Icon } from "@/components/icons";
import {
  beginRecording,
  playOn,
  saveRecording,
} from "@/components/macros/actions";
import { formatMs, loopMs } from "@/components/macros/model";
import { useShortcuts } from "@/components/macros/shortcuts";
import {
  stopMacro,
  useMacros,
  usePlay,
  useRecording,
} from "@/components/macros/store";
import { RoundButton, Row } from "@/components/phone/screen";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import type { Device } from "@/types/device";

/**
 * The macro menu of a device window: record, stop, and play a macro on this
 * device. The shortcuts of the macros play on this device while the window
 * has focus.
 */
export function MacroMenu({ device }: { device: Device }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const { macros } = useMacros();
  const recording = useRecording(device.id);
  const play = usePlay(device.id);
  const running = device.status === "running";
  const playing = play?.state === "playing";
  useShortcuts(() => device.id);

  const close = () => setOpen(false);

  return (
    <>
      <RoundButton
        label={t("macros.menu.label")}
        aria-haspopup="dialog"
        onClick={() => setOpen(true)}
      >
        <Icon name="play" className="size-4" />
      </RoundButton>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{t("macros.title")}</DialogTitle>
            <DialogDescription className="sr-only">
              {t("macros.menu.label")}
            </DialogDescription>
          </DialogHeader>
          <div className="-mx-4 flex max-h-[60vh] flex-col overflow-y-auto">
            {recording ? (
              <Row
                icon={<Icon name="stop" className="size-5" />}
                label={t("macros.record.stop")}
                chevron={false}
                onPress={() => {
                  close();
                  void saveRecording(device.id, t);
                }}
              />
            ) : (
              <Row
                icon={<Icon name="record" className="size-5" />}
                label={t("macros.record.start")}
                description={running ? undefined : t("macros.needsRunning")}
                chevron={false}
                disabled={!running}
                onPress={() => {
                  close();
                  void beginRecording(device.id, t);
                }}
              />
            )}
            {playing ? (
              <Row
                icon={<Icon name="stop" className="size-5" />}
                label={t("macros.stopName", { name: play.macroName })}
                chevron={false}
                onPress={() => {
                  close();
                  void stopMacro([device.id], t("macros.errors.stop"));
                }}
              />
            ) : null}
            {macros.map((macro) => (
              <Row
                key={macro.id}
                icon={<Icon name="play" className="size-5" />}
                label={macro.name}
                description={t("macros.rowFacts", {
                  count: macro.steps.length,
                  time: formatMs(loopMs(macro.steps)),
                })}
                detail={macro.shortcut ?? undefined}
                chevron={false}
                disabled={!running || playing || macro.steps.length === 0}
                onPress={() => {
                  close();
                  void playOn(macro, [device.id], t);
                }}
              />
            ))}
            {macros.length === 0 ? (
              <p className="text-muted px-4 py-3 text-sm">
                {t("macros.empty")}
              </p>
            ) : null}
          </div>
        </DialogContent>
      </Dialog>
    </>
  );
}
