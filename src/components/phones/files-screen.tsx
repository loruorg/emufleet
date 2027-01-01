"use client";

import { open } from "@tauri-apps/plugin-dialog";
import { type FormEvent, useId, useState } from "react";
import { useTranslation } from "react-i18next";

import { useLast } from "@/components/compat/use-last";
import { Close, Plus } from "@/components/icons";
import { Photos } from "@/components/icons/phones";
import { useLayer } from "@/components/phone/layer";
import {
  Group,
  Pill,
  RoundButton,
  Row,
  Screen,
} from "@/components/phone/screen";
import { attempt, change } from "@/components/phones/actions";
import {
  fileName,
  isPhoto,
  pathProblem,
  withAdded,
} from "@/components/phones/files-model";
import { PhoneGuard } from "@/components/phones/phone-screen";
import { ReopenLine } from "@/components/phones/reopen-line";
import { UnseenNote } from "@/components/phones/unseen-note";
import { Segmented } from "@/components/settings/primitives";
import { useShell } from "@/components/shell/shell-context";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { useFileDropClaim } from "@/lib/file-drop-claim";
import { cn } from "@/lib/utils";
import type { Phone, PhoneFile } from "@/types/phones";

export function FilesScreen({ id }: { id: string }) {
  return <PhoneGuard id={id}>{(phone) => <Files phone={phone} />}</PhoneGuard>;
}

/** A file in the editor: an old one, or `null` for a new one. */
type Editing = { file: PhoneFile | null };

function Files({ phone }: { phone: Phone }) {
  const { t } = useTranslation();
  const { stack } = useShell();
  const { depth } = useLayer();
  const { files } = phone.device;
  const [over, setOver] = useState(false);
  const [editing, setEditing] = useState<Editing | null>(null);
  const photos = files.filter(isPhoto);
  const others = files.filter((file) => !isPhoto(file));

  const save = (next: PhoneFile[]) => change(phone, { files: next });
  const add = (paths: string[]) => save(withAdded(files, paths, Date.now()));
  useFileDropClaim(stack.length === depth, { onOver: setOver, onDrop: add });

  const choose = () =>
    attempt(phone.name, async () => {
      const picked = await open({
        title: t("phones.files.choose"),
        multiple: true,
        directory: false,
      });
      if (picked) add(Array.isArray(picked) ? picked : [picked]);
    });
  const remove = (file: PhoneFile) =>
    save(files.filter((entry) => entry.path !== file.path));

  const list = (title: string, entries: PhoneFile[]) =>
    entries.length > 0 ? (
      <Group title={title}>
        {entries.map((file) => (
          <FileRow
            key={file.path}
            file={file}
            onPress={() => setEditing({ file })}
            onRemove={() => remove(file)}
          />
        ))}
      </Group>
    ) : null;

  return (
    <Screen title={t("phones.files.title")}>
      <UnseenNote phone={phone} path="files" />
      <div className="px-4 pb-6">
        <button
          type="button"
          onClick={() => void choose()}
          className={cn(
            "add-area bg-panel text-ink flex w-full flex-col items-center px-6 py-8 text-center",
            over && "bg-raised",
          )}
        >
          <Photos className="size-9" weight={1.2} />
          <span className="mt-3 text-base font-medium">
            {t(over ? "phones.files.drop" : "phones.files.add")}
          </span>
          <span className="text-muted mt-1 max-w-[32ch] text-sm text-pretty">
            {t("phones.files.addNote")}
          </span>
        </button>
      </div>
      {list(t("phones.files.photos"), photos)}
      {list(t("phones.files.others"), others)}
      <Group>
        <Row
          icon={<Plus className="size-5" />}
          label={t("phones.files.path")}
          description={t("phones.files.pathNote")}
          chevron={false}
          onPress={() => setEditing({ file: null })}
        />
      </Group>
      <ReopenLine phone={phone} />
      <FileSheet
        editing={editing}
        files={files}
        onClose={() => setEditing(null)}
        onSave={(next, old) =>
          save(
            old
              ? files.map((file) => (file.path === old.path ? next : file))
              : [...files, next],
          )
        }
      />
    </Screen>
  );
}

function FileRow({
  file,
  onPress,
  onRemove,
}: {
  file: PhoneFile;
  onPress: () => void;
  onRemove: () => void;
}) {
  const { t } = useTranslation();
  const name = fileName(file.path);
  return (
    <div className="split-row flex items-center">
      <button
        type="button"
        data-pressable
        onClick={onPress}
        className="group-row min-h-12 min-w-0 flex-1 py-2.5 pr-2 pl-4 text-left"
      >
        <span
          className={cn(
            "block text-base leading-5 break-words",
            file.is_missing ? "text-muted line-through" : "text-ink",
          )}
        >
          {name}
        </span>
        <span className="font-data text-muted mt-0.5 block text-xs wrap-anywhere">
          {file.is_missing ? t("phones.files.missing") : file.path}
        </span>
      </button>
      <RoundButton
        label={t("phones.files.remove", { name })}
        onClick={onRemove}
        className="text-muted hover:text-ink mr-2"
      >
        <Close className="size-4" />
      </RoundButton>
    </div>
  );
}

function FileSheet({
  editing: live,
  files,
  onClose,
  onSave,
}: {
  editing: Editing | null;
  files: PhoneFile[];
  onClose: () => void;
  onSave: (next: PhoneFile, old: PhoneFile | null) => void;
}) {
  const editing = useLast(live);
  return (
    <Dialog open={live !== null} onOpenChange={(next) => !next && onClose()}>
      <DialogContent>
        {editing && live ? (
          <FileForm
            file={editing.file}
            others={files.filter((file) => file.path !== editing.file?.path)}
            onClose={onClose}
            onSave={onSave}
          />
        ) : null}
      </DialogContent>
    </Dialog>
  );
}

const CONTENTS = ["file", "text", "missing"] as const;
type Content = (typeof CONTENTS)[number];

function FileForm({
  file,
  others,
  onClose,
  onSave,
}: {
  file: PhoneFile | null;
  others: PhoneFile[];
  onClose: () => void;
  onSave: (next: PhoneFile, old: PhoneFile | null) => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  const [path, setPath] = useState(file?.path ?? "");
  const [source, setSource] = useState(file?.file ?? "");
  const [text, setText] = useState(file?.text ?? "");
  const [content, setContent] = useState<Content>(
    file?.is_missing ? "missing" : file?.file ? "file" : "text",
  );
  const [told, setTold] = useState(false);
  const problem = pathProblem(path.trim(), others);

  const choose = async () => {
    const picked = await open({
      title: t("phones.files.chooseOne"),
      multiple: false,
      directory: false,
    }).catch(() => null);
    if (typeof picked === "string") setSource(picked);
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (problem || (content === "file" && !source)) {
      setTold(true);
      return;
    }
    onClose();
    const { text: _, file: __, is_missing: ___, ...rest } = file ?? {};
    onSave(
      {
        ...rest,
        path: path.trim(),
        ...(content === "missing"
          ? { is_missing: true }
          : content === "file"
            ? { file: source }
            : { text }),
      },
      file,
    );
  };

  return (
    <form onSubmit={submit} className="flex min-h-0 flex-col gap-4">
      <DialogHeader>
        <DialogTitle>
          {file ? fileName(file.path) : t("phones.files.path")}
        </DialogTitle>
        <DialogDescription className="sr-only">
          {t("phones.files.pathNote")}
        </DialogDescription>
      </DialogHeader>
      <div className="flex flex-col gap-1.5">
        <label htmlFor={id} className="text-muted text-sm">
          {t("phones.files.where")}
        </label>
        <Input
          id={id}
          autoFocus={file === null}
          value={path}
          placeholder="/sdcard/Download/note.txt"
          autoComplete="off"
          spellCheck={false}
          aria-invalid={(told && problem !== null) || undefined}
          onChange={(event) => setPath(event.target.value)}
          className="font-data text-sm"
        />
        {told && problem ? (
          <p role="alert" className="text-ink text-sm">
            {t(`phones.files.problems.${problem}`)}
          </p>
        ) : null}
      </div>
      <Segmented
        label={t("phones.files.content")}
        value={content}
        options={CONTENTS.map((value) => ({
          value,
          label: t(`phones.files.contents.${value}`),
        }))}
        onChange={setContent}
        layoutId="phone-file-content"
      />
      {content === "text" ? (
        <textarea
          value={text}
          rows={5}
          spellCheck={false}
          aria-label={t("phones.files.contents.text")}
          onChange={(event) => setText(event.target.value)}
          className="bg-sunken text-ink font-data min-h-28 w-full resize-none rounded-md px-3.5 py-3 text-sm outline-none"
        />
      ) : null}
      {content === "file" ? (
        <div className="flex items-center justify-between gap-3">
          <span className="font-data text-muted min-w-0 text-xs wrap-anywhere">
            {source || t("phones.files.noSource")}
          </span>
          <Pill className="shrink-0" onClick={() => void choose()}>
            {t("phones.files.pick")}
          </Pill>
        </div>
      ) : null}
      {content === "missing" ? (
        <p className="text-muted text-sm text-pretty">
          {t("phones.files.missingNote")}
        </p>
      ) : null}
      <DialogFooter className="flex-col-reverse items-stretch">
        <Pill tone="ghost" className="h-11 w-full" onClick={onClose}>
          {t("common.buttons.cancel")}
        </Pill>
        <Pill type="submit" tone="solid" size="lg" className="w-full">
          {t("phones.save")}
        </Pill>
      </DialogFooter>
    </form>
  );
}
