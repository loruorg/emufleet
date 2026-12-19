"use client";

import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { Field, Range, Segmented } from "@/components/inspector/kit";
import type { EditorState } from "@/components/keymap/editor-state";
import {
  keyLabel,
  newlyPressed,
  padLabel,
  pressedButtons,
} from "@/components/keymap/model";
import { WASD } from "@/components/keymap/templates";
import { gamepadsSupported } from "@/components/keymap/use-keymap";
import { Pill } from "@/components/phone/screen";
import type { Control, Stick } from "@/types/keymap";

const ARROWS = {
  up: "ArrowUp",
  down: "ArrowDown",
  left: "ArrowLeft",
  right: "ArrowRight",
};

/** What a field of the editor is waiting for: a key or a gamepad button. */
type Listening = { kind: "key" } | { kind: "pad" } | null;

/** The fields of the selected control. */
export function ControlFields({
  control,
  editor,
  onDelete,
}: {
  control: Control;
  editor: EditorState;
  onDelete: () => void;
}) {
  const { t } = useTranslation();
  const [listening, setListening] = useState<Listening>(null);
  const set = (patch: Record<string, unknown>) =>
    editor.change(control.id, patch as Partial<Control>);

  useAssign(listening, setListening, (value) => {
    if (typeof value === "string") set({ key: value });
    else set({ pad: value });
  });

  const keyName =
    control.kind === "aim" ? t("keymap.editor.aimKey") : t("keymap.editor.key");

  return (
    <div className="flex flex-col gap-3">
      <p className="text-ink px-1 text-sm font-medium">
        {t(`keymap.kind.${control.kind}`)}
      </p>

      {control.kind === "joystick" ? (
        <>
          <Field label={t("keymap.editor.keys")}>
            <Segmented
              label={t("keymap.editor.keys")}
              value={control.up === "ArrowUp" ? "arrows" : "wasd"}
              onChange={(next) => set(next === "arrows" ? ARROWS : WASD)}
              options={[
                { value: "wasd", label: t("keymap.editor.wasd") },
                { value: "arrows", label: t("keymap.editor.arrows") },
              ]}
            />
          </Field>
          <StickField control={control} onChange={(stick) => set({ stick })} />
        </>
      ) : (
        <div className="grid grid-cols-2 gap-2">
          <Field label={keyName}>
            <Assign
              waiting={listening?.kind === "key"}
              waitingText={t("keymap.editor.pressKey")}
              value={keyLabel(control.key) || t("keymap.editor.noKey")}
              onAssign={() => setListening({ kind: "key" })}
              onClear={control.key ? () => set({ key: null }) : undefined}
            />
          </Field>
          <Field label={t("keymap.editor.pad")}>
            <Assign
              waiting={listening?.kind === "pad"}
              waitingText={t("keymap.editor.pressButton")}
              value={padLabel(control.pad) || t("keymap.editor.noButton")}
              disabled={!gamepadsSupported()}
              onAssign={() => setListening({ kind: "pad" })}
              onClear={
                control.pad !== null ? () => set({ pad: null }) : undefined
              }
            />
          </Field>
        </div>
      )}

      {listening ? (
        <p role="status" className="text-muted px-1 text-xs">
          {listening.kind === "key"
            ? t("keymap.editor.waitingKey")
            : t("keymap.editor.waitingPad")}
        </p>
      ) : !gamepadsSupported() ? (
        <p className="text-muted px-1 text-xs">
          {t("keymap.editor.noGamepads")}
        </p>
      ) : null}

      {control.kind === "repeat" ? (
        <Field label={t("keymap.editor.rate")} aside={String(control.rate)}>
          <Range
            label={t("keymap.editor.rate")}
            min={1}
            max={30}
            value={control.rate}
            onChange={(rate) => set({ rate })}
          />
        </Field>
      ) : null}

      {control.kind === "swipe" ? (
        <Field
          label={t("keymap.editor.time")}
          aside={`${control.ms} ms`}
          hint={t("keymap.editor.swipeNote")}
        >
          <Range
            label={t("keymap.editor.time")}
            min={50}
            max={1000}
            step={10}
            value={control.ms}
            onChange={(ms) => set({ ms })}
          />
        </Field>
      ) : null}

      {control.kind === "aim" ? (
        <>
          <Field
            label={t("keymap.editor.sensitivity")}
            aside={control.sensitivity.toFixed(1)}
          >
            <Range
              label={t("keymap.editor.sensitivity")}
              min={0.2}
              max={4}
              step={0.1}
              value={control.sensitivity}
              onChange={(sensitivity) => set({ sensitivity })}
            />
          </Field>
          <StickField control={control} onChange={(stick) => set({ stick })} />
        </>
      ) : null}

      {control.kind === "fire" ? (
        <p className="text-muted px-1 text-xs">{t("keymap.editor.fireNote")}</p>
      ) : null}

      <div>
        <Pill size="sm" tone="ghost" onClick={onDelete}>
          {t("keymap.editor.deleteControl")}
        </Pill>
      </div>
    </div>
  );
}

function StickField({
  control,
  onChange,
}: {
  control: { stick: Stick | null };
  onChange: (stick: Stick | null) => void;
}) {
  const { t } = useTranslation();
  return (
    <Field label={t("keymap.editor.stick")}>
      <Segmented
        label={t("keymap.editor.stick")}
        value={control.stick ?? "none"}
        disabled={!gamepadsSupported()}
        onChange={(next) => onChange(next === "none" ? null : next)}
        options={[
          { value: "left", label: t("keymap.editor.stickLeft") },
          { value: "right", label: t("keymap.editor.stickRight") },
          { value: "none", label: t("keymap.editor.stickNone") },
        ]}
      />
    </Field>
  );
}

/** A button that shows a key or pad button and waits for a new one. */
function Assign({
  waiting,
  waitingText,
  value,
  onAssign,
  onClear,
  disabled = false,
}: {
  waiting: boolean;
  waitingText: string;
  value: string;
  onAssign: () => void;
  onClear?: () => void;
  disabled?: boolean;
}) {
  const { t } = useTranslation();
  return (
    <div className="flex items-center gap-1">
      <Pill
        size="sm"
        tone={waiting ? "solid" : "soft"}
        disabled={disabled}
        aria-live="polite"
        onClick={onAssign}
        className="font-data min-w-0 flex-1"
      >
        <span className="truncate">{waiting ? waitingText : value}</span>
      </Pill>
      {onClear && !waiting ? (
        <Pill size="sm" tone="ghost" onClick={onClear}>
          {t("keymap.editor.clear")}
        </Pill>
      ) : null}
    </div>
  );
}

/**
 * Wait for the next key (any but Esc, which stops) or the next gamepad
 * button that was not held when the wait began.
 */
function useAssign(
  listening: Listening,
  setListening: (next: Listening) => void,
  assign: (value: string | number) => void,
) {
  const live = useRef(assign);
  live.current = assign;

  useEffect(() => {
    if (listening?.kind !== "key") return;
    const onKey = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      if (event.code !== "Escape") live.current(event.code);
      setListening(null);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [listening, setListening]);

  useEffect(() => {
    if (listening?.kind !== "pad" || !gamepadsSupported()) return;
    const held = () => {
      const pad = navigator.getGamepads().find((gamepad) => gamepad?.connected);
      return pad ? pressedButtons(pad.buttons) : new Set<number>();
    };
    const before = held();
    let frame = 0;
    const read = () => {
      const button = newlyPressed(before, held());
      if (button !== null) {
        live.current(button);
        setListening(null);
        return;
      }
      frame = window.requestAnimationFrame(read);
    };
    frame = window.requestAnimationFrame(read);
    const onKey = (event: KeyboardEvent) => {
      if (event.code === "Escape") setListening(null);
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.cancelAnimationFrame(frame);
      window.removeEventListener("keydown", onKey, true);
    };
  }, [listening, setListening]);
}
