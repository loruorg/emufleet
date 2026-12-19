"use client";

import { open, save } from "@tauri-apps/plugin-dialog";
import { useState } from "react";
import { useTranslation } from "react-i18next";

import { Field, Segmented, TextInput } from "@/components/inspector/kit";
import { ControlFields } from "@/components/keymap/control-fields";
import {
  blankProfile,
  type EditorState,
  newControl,
} from "@/components/keymap/editor-state";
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
import { Pill } from "@/components/phone/screen";
import { messageOf } from "@/hooks/use-fleet";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import type { ControlKind, HintMode } from "@/types/keymap";

const KINDS: ControlKind[] = [
  "tap",
  "hold",
  "repeat",
  "swipe",
  "joystick",
  "aim",
  "fire",
];

const FILE_FILTER = [{ name: "EmuFleet keymap", extensions: ["json"] }];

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
