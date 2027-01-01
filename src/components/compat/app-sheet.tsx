"use client";

import { type FormEvent, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { askRemove, changeName, launchApp } from "@/components/compat/actions";
import { AppIcon } from "@/components/compat/app-icon";
import { APP_SCREEN } from "@/components/compat/app-screen";
import { useAppPhase } from "@/components/compat/app-tile";
import { problemNote } from "@/components/compat/problem-copy";
import { PutOnPhones } from "@/components/compat/put-on-phones";
import { useLast } from "@/components/compat/use-last";
import { FolderField } from "@/components/folder/folder-field";
import { Eye, PhonesMark, Play, Rename, Stop, Trash } from "@/components/icons";
import { Pill, Row } from "@/components/phone/screen";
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
import { closeApp, setAppOptions, useCompatApp } from "@/hooks/use-compat";
import type { CompatApp } from "@/types/compat";

const MAX_NAME_CHARS = 100;

/** What an app can do, for a long press or a right click on its icon. */
export function AppSheet({
  appId,
  onClose,
}: {
  appId: string | null;
  onClose: () => void;
}) {
  const live = useCompatApp(appId);
  const app = useLast(live);
  const [renaming, setRenaming] = useState<CompatApp | null>(null);

  // An app that is removed elsewhere takes its sheet with it.
  useEffect(() => {
    if (appId && !live) onClose();
  }, [appId, live, onClose]);

  return (
    <>
      <Dialog open={live !== null} onOpenChange={(open) => !open && onClose()}>
        <DialogContent>
          {app ? (
            <Menu
              app={app}
              onClose={onClose}
              onRename={() => {
                onClose();
                setRenaming(app);
              }}
            />
          ) : null}
        </DialogContent>
      </Dialog>
      <RenameSheet app={renaming} onClose={() => setRenaming(null)} />
    </>
  );
}

function Menu({
  app,
  onClose,
  onRename,
}: {
  app: CompatApp;
  onClose: () => void;
  onRename: () => void;
}) {
  const { t } = useTranslation();
  const { push } = useShell();
  const phase = useAppPhase(app);
  const [putting, setPutting] = useState(false);
  const open = phase === "running" || phase === "opening";

  /** A row that ends the sheet, then acts. */
  const then = (act: () => void) => () => {
    onClose();
    act();
  };

  if (putting)
    return (
      <PutOnPhones
        app={app}
        onBack={() => setPutting(false)}
        onRefused={onClose}
      />
    );

  return (
    <>
      <DialogHeader className="flex-row items-center gap-3">
        <AppIcon name={app.name} icon={app.icon} className="size-11" />
        <span className="min-w-0">
          <DialogTitle className="line-clamp-2 break-words" dir="auto">
            {app.name}
          </DialogTitle>
          <DialogDescription
            className={phase === "failed" ? "mt-0.5" : "sr-only"}
          >
            {phase === "failed" && app.failure
              ? problemNote(t, app.failure)
              : t("compat.menu.label")}
          </DialogDescription>
        </span>
      </DialogHeader>
      <div className="-mx-4 flex flex-col">
        {open ? (
          <Row
            icon={<Stop className="size-5" />}
            label={t("compat.menu.close")}
            chevron={false}
            onPress={then(() => void closeApp(app.id))}
          />
        ) : (
          <Row
            icon={<Play className="size-5" />}
            label={t("compat.menu.open")}
            chevron={false}
            disabled={phase === "closing"}
            onPress={then(() => launchApp(app))}
          />
        )}
        <FolderField
          value={app.options.folder}
          onChange={(folder) => setAppOptions(app.id, { folder })}
        />
        <Row
          icon={<PhonesMark className="size-5" />}
          label={t("compat.menu.put")}
          onPress={() => setPutting(true)}
        />
        <Row
          icon={<Rename className="size-5" />}
          label={t("compat.menu.rename")}
          chevron={false}
          onPress={onRename}
        />
        <Row
          icon={<Eye className="size-5" />}
          label={t("compat.menu.details")}
          chevron={false}
          onPress={then(() => push(APP_SCREEN, { id: app.id }))}
        />
        <Row
          icon={<Trash className="size-5" />}
          label={t("compat.menu.remove")}
          chevron={false}
          onPress={then(() => void askRemove(app))}
        />
      </div>
    </>
  );
}

function RenameSheet({
  app: live,
  onClose,
}: {
  app: CompatApp | null;
  onClose: () => void;
}) {
  const app = useLast(live);
  return (
    <Dialog open={live !== null} onOpenChange={(open) => !open && onClose()}>
      <DialogContent>
        {app ? <RenameForm app={app} onClose={onClose} /> : null}
      </DialogContent>
    </Dialog>
  );
}

/** Mounted with the sheet, so it starts with the name of today, selected. */
function RenameForm({ app, onClose }: { app: CompatApp; onClose: () => void }) {
  const { t } = useTranslation();
  const [name, setName] = useState(app.name);
  const trimmed = name.trim();
  const valid = trimmed.length > 0 && trimmed !== app.name;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!valid) return;
    onClose();
    void changeName(app, trimmed);
  };

  return (
    <form onSubmit={submit} className="flex flex-col gap-4">
      <DialogHeader>
        <DialogTitle>{t("compat.rename.title")}</DialogTitle>
        <DialogDescription className="sr-only">
          {t("compat.rename.body")}
        </DialogDescription>
      </DialogHeader>
      <Input
        autoFocus
        name="name"
        value={name}
        maxLength={MAX_NAME_CHARS}
        aria-label={t("compat.rename.field")}
        onFocus={(event) => event.target.select()}
        onChange={(event) => setName(event.target.value)}
      />
      <DialogFooter className="flex-col-reverse items-stretch">
        <Pill tone="ghost" className="h-11 w-full" onClick={onClose}>
          {t("common.buttons.cancel")}
        </Pill>
        <Pill
          type="submit"
          tone="solid"
          size="lg"
          className="w-full"
          disabled={!valid}
        >
          {t("compat.rename.save")}
        </Pill>
      </DialogFooter>
    </form>
  );
}
