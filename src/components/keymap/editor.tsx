"use client";

import { open, save } from "@tauri-apps/plugin-dialog";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { Field, Range, Segmented, TextInput } from "@/components/inspector/kit";
import {
  chipClass,
  inside,
  JoystickKeys,
  Ring,
  useControlLabel,
} from "@/components/keymap/markers";
import {
  clamp01,
  keyLabel,
  newControlId,
  newlyPressed,
  padLabel,
  pressedButtons,
} from "@/components/keymap/model";
import {
  deleteProfile,
  exportProfile,
  importProfile,
  openEditor,
  saveProfile,
  setControlsOn,
  setKeymapSettings,
  useKeymaps,
} from "@/components/keymap/store";
import {
  TEMPLATE_IDS,
  type TemplateId,
  templateControls,
} from "@/components/keymap/templates";
import { gamepadsSupported } from "@/components/keymap/use-keymap";
import { Pill } from "@/components/phone/screen";
import { messageOf } from "@/hooks/use-fleet";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import { cn } from "@/lib/utils";
import type {
  Control,
  ControlKind,
  Fraction,
  HintMode,
  KeymapProfile,
  Stick,
} from "@/types/keymap";

const KINDS: ControlKind[] = [
  "tap",
  "hold",
  "repeat",
  "swipe",
  "joystick",
  "aim",
  "fire",
];

const WASD = { up: "KeyW", down: "KeyS", left: "KeyA", right: "KeyD" };
const ARROWS = {
  up: "ArrowUp",
  down: "ArrowDown",
  left: "ArrowLeft",
  right: "ArrowRight",
};

const FILE_FILTER = [{ name: "EmuFleet keymap", extensions: ["json"] }];

/** A new control of a kind, at the screen center. */
function newControl(kind: ControlKind, controls: Control[]): Control {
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

function blankProfile(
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

/** What a field of the editor is waiting for: a key or a gamepad button. */
type Listening = { kind: "key" } | { kind: "pad" } | null;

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

/* -------------------------------------------------------------------------
 * On the screen
 * ---------------------------------------------------------------------- */

/**
 * The controls on top of the screen, to select and drag. A joystick and aim
 * have a handle on the right of their ring to set the size; a swipe has a
 * handle at its end. A click on the screen away from a control clears the
 * selection. The device gets no input while the editor is open.
 */
export function EditorOverlay({ editor }: { editor: EditorState }) {
  const { t } = useTranslation();
  const label = useControlLabel();
  const root = useRef<HTMLDivElement>(null);
  const drag = useRef<{
    id: string;
    part: "body" | "size" | "end";
    pointer: number;
  } | null>(null);

  const fractionAt = (event: React.PointerEvent): Fraction | null => {
    const box = root.current?.getBoundingClientRect();
    if (!box || box.width === 0 || box.height === 0) return null;
    return {
      x: clamp01((event.clientX - box.left) / box.width),
      y: clamp01((event.clientY - box.top) / box.height),
    };
  };

  const start = (
    event: React.PointerEvent,
    id: string,
    part: "body" | "size" | "end",
  ) => {
    if (event.button !== 0) return;
    event.stopPropagation();
    event.preventDefault();
    editor.select(id);
    drag.current = { id, part, pointer: event.pointerId };
    root.current?.setPointerCapture(event.pointerId);
  };

  const onMove = (event: React.PointerEvent) => {
    const active = drag.current;
    if (!active || active.pointer !== event.pointerId) return;
    const point = fractionAt(event);
    if (!point) return;
    const control = editor.draft.controls.find((c) => c.id === active.id);
    if (!control) return;
    if (active.part === "body") {
      editor.change(control.id, round(point));
    } else if (active.part === "end" && control.kind === "swipe") {
      editor.change(control.id, { to: round(point) } as Partial<Control>);
    } else if (
      active.part === "size" &&
      (control.kind === "joystick" || control.kind === "aim")
    ) {
      const radius = Math.min(
        0.5,
        Math.max(0.02, Math.abs(point.x - control.x)),
      );
      editor.change(control.id, {
        radius: Math.round(radius * 1000) / 1000,
      } as Partial<Control>);
    }
  };

  const end = (event: React.PointerEvent) => {
    if (drag.current?.pointer !== event.pointerId) return;
    drag.current = null;
    if (root.current?.hasPointerCapture(event.pointerId)) {
      root.current.releasePointerCapture(event.pointerId);
    }
  };

  const selectedId = editor.selected?.id ?? null;

  return (
    <div
      ref={root}
      data-keymap-editor
      role="group"
      aria-label={t("keymap.editor.label")}
      className="absolute inset-0 touch-none bg-black/20 [container-type:size]"
      onPointerDown={(event) => {
        if (event.target === event.currentTarget) editor.select(null);
      }}
      onPointerMove={onMove}
      onPointerUp={end}
      onPointerCancel={end}
    >
      {editor.draft.controls.map((control) => {
        const selected = control.id === selectedId;
        const ringed = control.kind === "joystick" || control.kind === "aim";
        return (
          <div key={control.id}>
            {ringed ? (
              <Ring
                x={control.x}
                y={control.y}
                radius={control.radius}
                selected={selected}
              />
            ) : null}
            {control.kind === "joystick" ? (
              <JoystickKeys control={control} />
            ) : null}
            {control.kind === "swipe" ? (
              <SwipeLine
                from={control}
                to={control.to}
                selected={selected}
                onEnd={(event) => start(event, control.id, "end")}
              />
            ) : null}
            <button
              type="button"
              aria-label={`${t(`keymap.kind.${control.kind}`)} ${keyLabel(control.key)}`.trim()}
              aria-pressed={selected}
              onPointerDown={(event) => start(event, control.id, "body")}
              onKeyDown={(event) => nudge(event, control, editor)}
              className={cn(
                chipClass(selected),
                "cursor-grab outline-none focus-visible:ring-2 focus-visible:ring-white active:cursor-grabbing",
                control.kind === "joystick" && "h-3 min-w-3 px-0",
              )}
              style={
                control.kind === "joystick"
                  ? { left: `${control.x * 100}%`, top: `${control.y * 100}%` }
                  : inside(control.x, control.y)
              }
            >
              {control.kind === "joystick" ? "" : label(control) || "·"}
            </button>
            {ringed && selected ? (
              <button
                type="button"
                aria-label={t("keymap.editor.radius")}
                onPointerDown={(event) => start(event, control.id, "size")}
                className="absolute size-4 -translate-x-1/2 -translate-y-1/2 cursor-ew-resize rounded-full bg-white"
                style={{
                  left: `${(control.x + control.radius) * 100}%`,
                  top: `${control.y * 100}%`,
                }}
              />
            ) : null}
          </div>
        );
      })}
    </div>
  );
}

function round(point: Fraction): Fraction {
  return {
    x: Math.round(point.x * 1000) / 1000,
    y: Math.round(point.y * 1000) / 1000,
  };
}

/** Arrow keys move a selected control by 1% of the screen. */
function nudge(
  event: React.KeyboardEvent,
  control: Control,
  editor: EditorState,
) {
  const step = event.shiftKey ? 0.05 : 0.01;
  const move: Record<string, [number, number]> = {
    ArrowLeft: [-step, 0],
    ArrowRight: [step, 0],
    ArrowUp: [0, -step],
    ArrowDown: [0, step],
  };
  const delta = move[event.key];
  if (!delta) return;
  event.preventDefault();
  editor.select(control.id);
  editor.change(
    control.id,
    round({
      x: clamp01(control.x + delta[0]),
      y: clamp01(control.y + delta[1]),
    }),
  );
}

/** The line of a swipe and the handle at its end. */
function SwipeLine({
  from,
  to,
  selected,
  onEnd,
}: {
  from: Fraction;
  to: Fraction;
  selected: boolean;
  onEnd: (event: React.PointerEvent) => void;
}) {
  return (
    <>
      <svg
        aria-hidden="true"
        className="pointer-events-none absolute inset-0 size-full overflow-visible"
      >
        <line
          x1={`${from.x * 100}%`}
          y1={`${from.y * 100}%`}
          x2={`${to.x * 100}%`}
          y2={`${to.y * 100}%`}
          stroke="white"
          strokeWidth={selected ? 2 : 1.5}
          strokeDasharray="4 4"
        />
      </svg>
      <span
        onPointerDown={onEnd}
        className={cn(
          "absolute size-4 -translate-x-1/2 -translate-y-1/2 cursor-move rounded-full border-2 border-white bg-black/60",
          !selected && "pointer-events-none",
        )}
        style={{ left: `${to.x * 100}%`, top: `${to.y * 100}%` }}
      />
    </>
  );
}

/* -------------------------------------------------------------------------
 * Below the screen
 * ---------------------------------------------------------------------- */

/**
 * The editor's controls below the screen: the profile, what to add, the
 * selected control, templates and files, and Save.
 */
export function EditorPanel({
  deviceId,
  pkg,
  editor,
  onSaved,
}: {
  deviceId: string;
  pkg: string | null;
  editor: EditorState;
  onSaved: () => void;
}) {
  const { t } = useTranslation();
  const { draft, setDraft, selected } = editor;
  const [confirmClose, setConfirmClose] = useState(false);
  const [busy, setBusy] = useState(false);

  const scope = draft.package ? "app" : "device";
  const setScope = (next: "app" | "device") => {
    setDraft((before) =>
      next === "app" && pkg
        ? { ...before, package: pkg, deviceId: null }
        : { ...before, package: null, deviceId },
    );
  };

  const add = (kind: ControlKind) => {
    const control = newControl(kind, draft.controls);
    setDraft((before) => ({
      ...before,
      controls: [
        ...before.controls.filter((c) => !(kind === "aim" && c.kind === "aim")),
        control,
      ],
    }));
    editor.select(control.id);
  };

  const remove = (id: string) => {
    setDraft((before) => ({
      ...before,
      controls: before.controls.filter((control) => control.id !== id),
    }));
    editor.select(null);
  };

  const applyTemplate = (id: TemplateId) => {
    setDraft((before) => ({
      ...before,
      name:
        before.controls.length === 0 || before.id === ""
          ? t(`keymap.editor.templates.${id}`)
          : before.name,
      controls: templateControls(id),
    }));
    editor.select(null);
  };

  const pick = (id: string) => {
    const found = editor.relevant.find((profile) => profile.id === id);
    const next =
      found ?? blankProfile(deviceId, pkg, t("keymap.editor.defaultName"));
    setDraft(next);
    editor.setSaved(found ?? null);
    editor.select(null);
  };

  const run = async (work: () => Promise<void>) => {
    setBusy(true);
    try {
      await work();
    } finally {
      setBusy(false);
    }
  };

  const onSave = () =>
    run(async () => {
      try {
        const stored = await saveProfile(draft);
        editor.setSaved(stored);
        setDraft(stored);
        showSuccessToast(t("keymap.toast.saved"));
        setControlsOn(deviceId, true);
        openEditor(null);
        onSaved();
      } catch (error) {
        showErrorToast(t("keymap.toast.saveFailed"), messageOf(error));
      }
    });

  const onDelete = () =>
    run(async () => {
      if (!draft.id) return;
      try {
        await deleteProfile(draft.id);
        pick("");
        onSaved();
      } catch (error) {
        showErrorToast(t("keymap.toast.deleteFailed"), messageOf(error));
      }
    });

  const onImport = () =>
    run(async () => {
      const path = await open({
        multiple: false,
        directory: false,
        filters: FILE_FILTER,
      });
      if (typeof path !== "string") return;
      try {
        const imported = await importProfile(path, deviceId);
        setDraft(imported);
        editor.setSaved(imported);
        showSuccessToast(t("keymap.toast.imported"));
        onSaved();
      } catch (error) {
        showErrorToast(t("keymap.toast.importFailed"), messageOf(error));
      }
    });

  const onExport = () =>
    run(async () => {
      if (!draft.id) return;
      const path = await save({
        defaultPath: `${draft.name}.json`,
        filters: FILE_FILTER,
      });
      if (!path) return;
      try {
        await exportProfile(draft.id, path);
        showSuccessToast(t("keymap.toast.exported"));
      } catch (error) {
        showErrorToast(t("keymap.toast.exportFailed"), messageOf(error));
      }
    });

  const close = () => {
    if (editor.dirty && !confirmClose) {
      setConfirmClose(true);
      return;
    }
    openEditor(null);
  };

  return (
    <section
      aria-label={t("keymap.editor.label")}
      className="inset-group sec-body w-full max-w-[26rem] p-4"
    >
      <div className="grid grid-cols-[minmax(0,1fr)_auto] items-end gap-2">
        <Field label={t("keymap.editor.name")} htmlFor={`${deviceId}-km-name`}>
          <TextInput
            id={`${deviceId}-km-name`}
            value={draft.name}
            maxLength={60}
            onChange={(event) =>
              setDraft((before) => ({ ...before, name: event.target.value }))
            }
          />
        </Field>
        <select
          aria-label={t("keymap.editor.profile")}
          value={draft.id}
          onChange={(event) => pick(event.target.value)}
          className="sec-pick"
        >
          <option value="">{t("keymap.editor.newProfile")}</option>
          {editor.relevant.map((profile) => (
            <option key={profile.id} value={profile.id}>
              {profile.name}
            </option>
          ))}
        </select>
      </div>

      <Field
        label={t("keymap.editor.scope")}
        hint={
          scope === "app" && draft.package
            ? t("keymap.editor.appIs", { package: draft.package })
            : pkg
              ? t("keymap.editor.deviceIs")
              : t("keymap.editor.appUnknown")
        }
      >
        <Segmented
          label={t("keymap.editor.scope")}
          value={scope}
          onChange={setScope}
          options={[
            {
              value: "app",
              label: t("keymap.editor.scopeApp"),
              disabled: !pkg && !draft.package,
            },
            { value: "device", label: t("keymap.editor.scopeDevice") },
          ]}
        />
      </Field>

      <Field label={t("keymap.editor.add")}>
        <div className="flex flex-wrap gap-1.5">
          {KINDS.map((kind) => (
            <Pill key={kind} size="sm" onClick={() => add(kind)}>
              {t(`keymap.kind.${kind}`)}
            </Pill>
          ))}
        </div>
      </Field>

      {selected ? (
        <ControlFields
          key={selected.id}
          control={selected}
          editor={editor}
          onDelete={() => remove(selected.id)}
        />
      ) : (
        <p className="text-muted px-1 text-xs text-pretty">
          {t("keymap.editor.selectHint")}
        </p>
      )}

      <Field label={t("keymap.editor.template")}>
        <div className="flex flex-wrap gap-1.5">
          {TEMPLATE_IDS.map((id) => (
            <Pill key={id} size="sm" onClick={() => applyTemplate(id)}>
              {t(`keymap.editor.templates.${id}`)}
            </Pill>
          ))}
        </div>
      </Field>

      <HintsField />

      <div className="flex flex-wrap gap-1.5">
        <Pill size="sm" disabled={busy} onClick={() => void onImport()}>
          {t("keymap.editor.import")}
        </Pill>
        <Pill
          size="sm"
          disabled={busy || !draft.id}
          onClick={() => void onExport()}
        >
          {t("keymap.editor.export")}
        </Pill>
        <Pill
          size="sm"
          tone="ghost"
          disabled={busy || !draft.id}
          onClick={() => void onDelete()}
        >
          {t("keymap.editor.deleteProfile")}
        </Pill>
      </div>

      <div className="flex items-center justify-end gap-2">
        {confirmClose ? (
          <span className="text-muted mr-auto text-xs">
            {t("keymap.editor.unsaved")}
          </span>
        ) : null}
        <Pill tone="ghost" onClick={close}>
          {confirmClose ? t("keymap.editor.discard") : t("keymap.editor.close")}
        </Pill>
        <Pill
          tone="solid"
          disabled={busy || draft.name.trim() === ""}
          onClick={() => void onSave()}
        >
          {t("keymap.editor.save")}
        </Pill>
      </div>
    </section>
  );
}

function HintsField() {
  const { t } = useTranslation();
  const { settings } = useKeymaps();
  return (
    <Field label={t("keymap.editor.hints")}>
      <Segmented
        label={t("keymap.editor.hints")}
        value={settings.hints}
        onChange={(hints: HintMode) =>
          void setKeymapSettings({ ...settings, hints }).catch(
            (error: unknown) =>
              showErrorToast(t("keymap.toast.saveFailed"), messageOf(error)),
          )
        }
        options={[
          { value: "show", label: t("keymap.editor.hintShow") },
          { value: "fade", label: t("keymap.editor.hintFade") },
          { value: "hide", label: t("keymap.editor.hintHide") },
        ]}
      />
    </Field>
  );
}

/** The fields of the selected control. */
function ControlFields({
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
