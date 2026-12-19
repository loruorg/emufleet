"use client";

import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import { newControlId } from "@/components/keymap/model";
import { useKeymaps } from "@/components/keymap/store";
import { WASD } from "@/components/keymap/templates";
import type { Control, ControlKind, KeymapProfile } from "@/types/keymap";

/** A new control of a kind, at the screen center. */
export function newControl(kind: ControlKind, controls: Control[]): Control {
  const base = { id: newControlId(controls, kind), x: 0.5, y: 0.5, pad: null };
  switch (kind) {
    case "tap":
    case "hold":
      return { ...base, kind, key: null };
    case "fire":
      return { ...base, kind, key: null, x: 0.82, y: 0.62 };
    case "repeat":
      return { ...base, kind, key: null, rate: 8 };
    case "swipe":
      return { ...base, kind, key: null, to: { x: 0.5, y: 0.3 }, ms: 150 };
    case "joystick":
      return {
        ...base,
        kind,
        key: null,
        x: 0.18,
        y: 0.72,
        radius: 0.08,
        ...WASD,
        stick: "left",
      };
    case "aim":
      return {
        ...base,
        kind,
        key: "Backquote",
        x: 0.62,
        y: 0.42,
        radius: 0.14,
        sensitivity: 1,
        stick: "right",
      };
  }
}

export function blankProfile(
  deviceId: string,
  pkg: string | null,
  name: string,
): KeymapProfile {
  return {
    id: "",
    name,
    package: pkg,
    deviceId: pkg ? null : deviceId,
    controls: [],
    updatedAt: "",
  };
}

/**
 * The editor's state for one device: a draft profile, the selected control,
 * and the profiles the device can pick from.
 */
export function useKeymapEditor(
  deviceId: string,
  editing: boolean,
  pkg: string | null,
  current: KeymapProfile | null,
) {
  const { t } = useTranslation();
  const keymaps = useKeymaps();
  const [draft, setDraft] = useState<KeymapProfile>(() =>
    blankProfile(deviceId, pkg, t("keymap.editor.defaultName")),
  );
  const [saved, setSaved] = useState<KeymapProfile | null>(null);
  const [selectedId, setSelectedId] = useState<string | null>(null);

  // Each time the editor opens, start from the profile in play, or a new one.
  // The app in front may be found after the editor opens: an untouched new
  // draft then takes its profile, or its package.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the draft is read only to see if it is untouched.
  useEffect(() => {
    if (!editing) return;
    setDraft(
      current ?? blankProfile(deviceId, pkg, t("keymap.editor.defaultName")),
    );
    setSaved(current);
    setSelectedId(null);
  }, [editing]);

  const pristine = draft.id === "" && draft.controls.length === 0;
  // biome-ignore lint/correctness/useExhaustiveDependencies: see above.
  useEffect(() => {
    if (!editing || !pristine) return;
    if (current) {
      setDraft(current);
      setSaved(current);
    } else if (pkg && draft.package !== pkg) {
      setDraft((before) => ({ ...before, package: pkg, deviceId: null }));
    }
  }, [editing, current?.id, pkg]);

  const change = useCallback((id: string, patch: Partial<Control>) => {
    setDraft((before) => ({
      ...before,
      controls: before.controls.map((control) =>
        control.id === id ? ({ ...control, ...patch } as Control) : control,
      ),
    }));
  }, []);

  const relevant = useMemo(
    () =>
      keymaps.profiles.filter(
        (profile) =>
          (pkg !== null && profile.package === pkg) ||
          profile.deviceId === deviceId,
      ),
    [keymaps.profiles, pkg, deviceId],
  );

  const selected =
    draft.controls.find((control) => control.id === selectedId) ?? null;
  const dirty =
    saved === null
      ? draft.controls.length > 0
      : JSON.stringify(saved) !== JSON.stringify(draft);

  return {
    draft,
    setDraft,
    saved,
    setSaved,
    selected,
    select: setSelectedId,
    change,
    dirty,
    relevant,
    settings: keymaps.settings,
  };
}

export type EditorState = ReturnType<typeof useKeymapEditor>;
