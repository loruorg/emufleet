"use client";

import type { TFunction } from "i18next";
import { useState } from "react";

import { Plus, Record as RecordMark, Stop } from "@/components/icons";
import {
  Actions,
  Body,
  Caption,
  Meter,
  Rows,
} from "@/components/inspector/kit";
import {
  beginRecording,
  importFromFile,
  saveRecording,
} from "@/components/macros/actions";
import { MacroEditor } from "@/components/macros/editor";
import { formatMs, loopMs, playedShare } from "@/components/macros/model";
import { PlaySheet } from "@/components/macros/play-sheet";
import {
  cancelRecording,
  stopMacro,
  useMacros,
  usePlay,
  useRecording,
} from "@/components/macros/store";
import { Pill } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import { IconAction, Note, QuietAction } from "@/components/ui/states";
import type { Device } from "@/types/device";
import type { Macro } from "@/types/macros";

/** A macro with no id: the editor saves it as a new one. */
const NEW_MACRO: Macro = {
  id: "",
  name: "",
  steps: [],
  shortcut: null,
  createdAt: "",
  updatedAt: "",
};

export function MacrosSummary({ device, t }: { device: Device; t: TFunction }) {
  const recording = useRecording(device.id);
  const play = usePlay(device.id);
  const { macros } = useMacros();
  if (recording)
    return <span className="text-ink">{t("macros.summary.recording")}</span>;
  if (play?.state === "playing")
    return <span className="text-ink">{t("macros.summary.playing")}</span>;
  return <span>{t("macros.summary.count", { count: macros.length })}</span>;
}

export function MacrosBody({ device, t }: { device: Device; t: TFunction }) {
  const shell = useShell();
  const { macros } = useMacros();
  const recording = useRecording(device.id);
  const play = usePlay(device.id);
  const [editing, setEditing] = useState<Macro | null>(null);
  const [playing, setPlaying] = useState<Macro | null>(null);
  const [busy, setBusy] = useState(false);
  const running = device.status === "running";
  const share = play ? playedShare(play) : null;

  return (
    <Body>
      {recording ? (
        <div className="flex flex-col gap-2">
          <Note className="px-1">{t("macros.record.hint")}</Note>
          <Actions fill>
            <Pill
              tone="solid"
              size="lg"
              disabled={busy}
              onClick={async () => {
                setBusy(true);
                await saveRecording(device.id, t);
                setBusy(false);
              }}
            >
              <Stop className="size-5" />
              {t("macros.record.stop")}
            </Pill>
          </Actions>
          <Actions fill>
            <Pill
              tone="ghost"
              disabled={busy}
              onClick={() =>
                void cancelRecording(device.id, t("macros.errors.record"))
              }
            >
              {t("macros.record.discard")}
            </Pill>
          </Actions>
        </div>
      ) : (
        <Actions fill>
          <Pill
            tone="solid"
            size="lg"
            disabled={!running || busy}
            onClick={async () => {
              setBusy(true);
              await beginRecording(device.id, t);
              setBusy(false);
            }}
          >
            <RecordMark className="size-5" />
            {t("macros.record.start")}
          </Pill>
        </Actions>
      )}
      {!running && !recording ? (
        <Note className="px-1">{t("macros.needsRunning")}</Note>
      ) : null}

      {play?.state === "playing" ? (
        <div className="flex flex-col gap-2">
          <Caption
            aside={t("macros.glass.step", {
              step: play.stepIndex + 1,
              steps: play.stepCount,
            })}
          >
            {play.macroName}
          </Caption>
          {share !== null ? (
            <Meter
              value={share}
              label={t("macros.progress", { name: play.macroName })}
            />
          ) : null}
          <Actions fill>
            <Pill
              tone="soft"
              onClick={() =>
                void stopMacro([device.id], t("macros.errors.stop"))
              }
            >
              <Stop className="size-4" />
              {t("macros.stop")}
            </Pill>
          </Actions>
        </div>
      ) : null}
      {play?.state === "failed" ? (
        <Note tone="error" className="px-1">
          {t("macros.glass.failed", {
            name: play.macroName,
            error: play.error ?? "",
          })}
        </Note>
      ) : null}

      <div className="flex flex-col gap-1">
        <Caption aside={macros.length > 0 ? String(macros.length) : undefined}>
          {t("macros.library")}
        </Caption>
        {macros.length === 0 ? (
          <Note className="px-1">{t("macros.empty")}</Note>
        ) : (
          <Rows label={t("macros.library")}>
            {macros.map((macro) => (
              <MacroRow
                key={macro.id}
                macro={macro}
                canPlay={running}
                onEdit={() => setEditing(macro)}
                onPlay={() => setPlaying(macro)}
                t={t}
              />
            ))}
          </Rows>
        )}
      </div>

      <Actions>
        <QuietAction onClick={() => setEditing(NEW_MACRO)}>
          <Plus className="size-4" />
          {t("macros.new")}
        </QuietAction>
        <QuietAction onClick={() => void importFromFile(t)}>
          {t("macros.import")}
        </QuietAction>
      </Actions>

      <MacroEditor macro={editing} onClose={() => setEditing(null)} />
      <PlaySheet
        macro={playing}
        deviceId={device.id}
        selectedIds={shell.selectedIds}
        onClose={() => setPlaying(null)}
      />
    </Body>
  );
}

function MacroRow({
  macro,
  canPlay,
  onEdit,
  onPlay,
  t,
}: {
  macro: Macro;
  canPlay: boolean;
  onEdit: () => void;
  onPlay: () => void;
  t: TFunction;
}) {
  return (
    <div className="group-row flex min-h-12 items-center gap-2 pr-2">
      <button
        type="button"
        data-pressable
        onClick={onEdit}
        aria-label={t("macros.edit", { name: macro.name })}
        className="flex min-w-0 flex-1 items-center gap-3 py-2.5 pl-4 text-left"
      >
        <span className="min-w-0 flex-1">
          <span className="text-ink block truncate text-base leading-5">
            {macro.name}
          </span>
          <span className="font-data text-muted mt-0.5 block text-xs leading-4">
            {t("macros.rowFacts", {
              count: macro.steps.length,
              time: formatMs(loopMs(macro.steps)),
            })}
          </span>
        </span>
        {macro.shortcut ? (
          <span className="font-data text-muted shrink-0 text-xs">
            {macro.shortcut}
          </span>
        ) : null}
      </button>
      <IconAction
        icon="play"
        label={t("macros.playName", { name: macro.name })}
        disabled={!canPlay || macro.steps.length === 0}
        onClick={onPlay}
      />
    </div>
  );
}
