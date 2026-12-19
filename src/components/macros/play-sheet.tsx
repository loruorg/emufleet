"use client";

import { useEffect, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { useSyncGroups } from "@/components/fleet/sync-store";
import { Play } from "@/components/icons";
import { Field, RowPicker, Segmented } from "@/components/inspector/kit";
import { formatMs, loopMs, readMs, SPEEDS } from "@/components/macros/model";
import { playMacro, readMacros } from "@/components/macros/store";
import { Pill } from "@/components/phone/screen";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { useDevices } from "@/hooks/use-devices";
import { isActiveStatus } from "@/lib/device-status";
import type { Macro, MacroRepeat, PlayTarget } from "@/types/macros";

type Place = "this" | "selected" | "group" | "all";
type RepeatMode = MacroRepeat["mode"];

/**
 * Where and how a macro plays: this device, the selected devices, a sync
 * group or every running device, at a speed, a number of times, until it is
 * stopped, or for a time. Each device plays on its own screen.
 */
export function PlaySheet({
  macro,
  deviceId,
  selectedIds,
  onClose,
}: {
  macro: Macro | null;
  /** The device the sheet was opened from. */
  deviceId: string | null;
  /** The selected devices, when the window has a selection. */
  selectedIds?: string[];
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const ids = useId();
  const devices = useDevices();
  const groups = useSyncGroups();
  const running = new Set(
    devices.filter((d) => isActiveStatus(d.status)).map((d) => d.id),
  );
  const selected = (selectedIds ?? []).filter((id) => running.has(id));

  const [place, setPlace] = useState<Place>("this");
  const [groupId, setGroupId] = useState<string>("");
  const [speed, setSpeed] = useState("1");
  const [mode, setMode] = useState<RepeatMode>("times");
  const [count, setCount] = useState("1");
  const [minutes, setMinutes] = useState("10");
  const [gap, setGap] = useState("0");
  const [busy, setBusy] = useState(false);

  // Start from the options last used, one time when the sheet opens.
  // biome-ignore lint/correctness/useExhaustiveDependencies: read once when the sheet opens.
  useEffect(() => {
    if (!macro) return;
    const last = readMacros().options;
    setSpeed(String(last.speed));
    setMode(last.repeat.mode);
    if (last.repeat.mode === "times") setCount(String(last.repeat.count));
    if (last.repeat.mode === "for")
      setMinutes(String(Math.max(1, Math.round(last.repeat.ms / 60_000))));
    setGap(String(last.gapMs));
    setPlace(deviceId && running.has(deviceId) ? "this" : "all");
  }, [macro?.id]);

  const firstGroup = groups[0]?.id ?? "";
  const chosenGroup = groupId || firstGroup;

  const target: PlayTarget | null =
    place === "this"
      ? deviceId && running.has(deviceId)
        ? { kind: "devices", deviceIds: [deviceId] }
        : null
      : place === "selected"
        ? selected.length > 0
          ? { kind: "devices", deviceIds: selected }
          : null
        : place === "group"
          ? chosenGroup
            ? { kind: "syncGroup", groupId: chosenGroup }
            : null
          : running.size > 0
            ? { kind: "allRunning" }
            : null;

  const repeat: MacroRepeat | null =
    mode === "times"
      ? (() => {
          const n = readMs(count, 100_000);
          return n && n >= 1 ? { mode, count: n } : null;
        })()
      : mode === "for"
        ? (() => {
            const n = readMs(minutes, 600);
            return n && n >= 1 ? { mode, ms: n * 60_000 } : null;
          })()
        : { mode };
  const gapMs = readMs(gap);
  const ready = target !== null && repeat !== null && gapMs !== null && !busy;

  const placeOptions = [
    {
      value: "this" as const,
      label: t("macros.play.this"),
      disabled: !deviceId || !running.has(deviceId),
    },
    {
      value: "selected" as const,
      label: t("macros.play.selected", { count: selected.length }),
      disabled: selected.length === 0,
    },
    {
      value: "group" as const,
      label: t("macros.play.group"),
      disabled: groups.length === 0,
    },
    {
      value: "all" as const,
      label: t("macros.play.all", { count: running.size }),
      disabled: running.size === 0,
    },
  ];

  return (
    <Dialog open={macro !== null} onOpenChange={(next) => !next && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{macro?.name}</DialogTitle>
          <DialogDescription>
            {macro
              ? t("macros.play.summary", {
                  count: macro.steps.length,
                  time: formatMs(loopMs(macro.steps, Number(speed) || 1)),
                })
              : null}
          </DialogDescription>
        </DialogHeader>
        <div className="flex flex-col gap-4">
          <Field label={t("macros.play.where")}>
            <Segmented
              label={t("macros.play.where")}
              value={place}
              options={placeOptions}
              onChange={setPlace}
            />
          </Field>
          {place === "group" && groups.length > 0 ? (
            <div className="flex items-center justify-between gap-3 px-1">
              <span className="text-muted text-sm">
                {t("macros.play.groupPick")}
              </span>
              <RowPicker
                label={t("macros.play.groupPick")}
                value={chosenGroup}
                options={groups.map((group) => ({
                  value: group.id,
                  label: group.name,
                }))}
                onChange={setGroupId}
              />
            </div>
          ) : null}
          <Field label={t("macros.play.speed")}>
            <Segmented
              label={t("macros.play.speed")}
              value={speed}
              options={SPEEDS.map((value) => ({
                value: String(value),
                label: `${value}x`,
              }))}
              onChange={setSpeed}
            />
          </Field>
          <Field label={t("macros.play.repeat")}>
            <Segmented
              label={t("macros.play.repeat")}
              value={mode}
              options={[
                { value: "times", label: t("macros.play.times") },
                { value: "forever", label: t("macros.play.forever") },
                { value: "for", label: t("macros.play.for") },
              ]}
              onChange={setMode}
            />
          </Field>
          <div className="grid grid-cols-2 gap-3">
            {mode === "times" ? (
              <Field label={t("macros.play.count")} htmlFor={`${ids}-count`}>
                <Input
                  id={`${ids}-count`}
                  className="font-data text-sm"
                  inputMode="numeric"
                  value={count}
                  onChange={(event) => setCount(event.target.value)}
                />
              </Field>
            ) : mode === "for" ? (
              <Field label={t("macros.play.minutes")} htmlFor={`${ids}-min`}>
                <Input
                  id={`${ids}-min`}
                  className="font-data text-sm"
                  inputMode="numeric"
                  value={minutes}
                  onChange={(event) => setMinutes(event.target.value)}
                />
              </Field>
            ) : (
              <div />
            )}
            <Field label={t("macros.play.gap")} htmlFor={`${ids}-gap`}>
              <Input
                id={`${ids}-gap`}
                className="font-data text-sm"
                inputMode="numeric"
                value={gap}
                onChange={(event) => setGap(event.target.value)}
              />
            </Field>
          </div>
        </div>
        <DialogFooter>
          <Pill
            tone="solid"
            size="lg"
            className="w-full"
            disabled={!ready}
            onClick={async () => {
              if (!macro || !target || !repeat || gapMs === null) return;
              setBusy(true);
              const run = await playMacro(
                macro.id,
                target,
                { speed: Number(speed), repeat, gapMs },
                t("macros.errors.play"),
              );
              setBusy(false);
              if (run) onClose();
            }}
          >
            <Play className="size-5" />
            {t("macros.play.start")}
          </Pill>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
