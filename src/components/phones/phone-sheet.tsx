"use client";

import { type FormEvent, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { useLast } from "@/components/compat/use-last";
import { Apps, Clone, Rename, Settings, Trash } from "@/components/icons";
import { Pill, Row } from "@/components/phone/screen";
import {
  askRemovePhone,
  makeAnother,
  renameTo,
} from "@/components/phones/actions";
import { PhoneFront } from "@/components/phones/front";
import { modelName } from "@/components/phones/names";
import { PHONE_SCREENS } from "@/components/phones/screens";
import { usePhoneApps } from "@/components/phones/use-phone-apps";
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
import { choosePhone, usePhone, usePhoneModel } from "@/hooks/use-phones";
import type { Phone } from "@/types/phones";

const MAX_NAME_CHARS = 60;

/** What a phone can do, for a long press or a right click on it. */
export function PhoneSheet({
  phoneId,
  onClose,
}: {
  phoneId: string | null;
  onClose: () => void;
}) {
  const live = usePhone(phoneId);
  const phone = useLast(live);
  const [renaming, setRenaming] = useState<Phone | null>(null);

  // A phone that is removed elsewhere takes its sheet with it.
  useEffect(() => {
    if (phoneId && !live) onClose();
  }, [phoneId, live, onClose]);

  return (
    <>
      <Dialog open={live !== null} onOpenChange={(open) => !open && onClose()}>
        <DialogContent>
          {phone ? (
            <Menu
              phone={phone}
              onClose={onClose}
              onRename={() => {
                onClose();
                setRenaming(phone);
              }}
            />
          ) : null}
        </DialogContent>
      </Dialog>
      <RenamePhone phone={renaming} onClose={() => setRenaming(null)} />
    </>
  );
}

function Menu({
  phone,
  onClose,
  onRename,
}: {
  phone: Phone;
  onClose: () => void;
  onRename: () => void;
}) {
  const { t } = useTranslation();
  const { setPane, push } = useShell();
  const model = usePhoneModel(phone.modelId);
  const apps = usePhoneApps(phone.id);

  /** A row that ends the sheet, then acts. */
  const then = (act: () => void) => () => {
    onClose();
    act();
  };

  return (
    <>
      <DialogHeader className="flex-row items-center gap-3.5">
        <PhoneFront model={model} height={52} />
        <span className="min-w-0">
          <DialogTitle className="line-clamp-2 break-words" dir="auto">
            {phone.name}
          </DialogTitle>
          <DialogDescription className="mt-0.5">
            {modelName(model, phone)}
          </DialogDescription>
        </span>
      </DialogHeader>
      <div className="-mx-4 flex flex-col">
        <Row
          icon={<Apps className="size-5" />}
          label={t("phones.show")}
          chevron={false}
          onPress={then(() => {
            choosePhone(phone.id);
            setPane("apps");
          })}
        />
        <Row
          icon={<Settings className="size-5" />}
          label={t("phones.settings")}
          chevron={false}
          onPress={then(() => push(PHONE_SCREENS.phone, { id: phone.id }))}
        />
        <Row
          icon={<Rename className="size-5" />}
          label={t("phones.rename.action")}
          chevron={false}
          onPress={onRename}
        />
        <Row
          icon={<Clone className="size-5" />}
          label={t("phones.another")}
          chevron={false}
          onPress={then(() => void makeAnother(phone))}
        />
        <Row
          icon={<Trash className="size-5" />}
          label={t("phones.remove.action")}
          chevron={false}
          onPress={then(() => void askRemovePhone(phone, apps.length))}
        />
      </div>
    </>
  );
}

export function RenamePhone({
  phone: live,
  onClose,
}: {
  phone: Phone | null;
  onClose: () => void;
}) {
  const phone = useLast(live);
  return (
    <Dialog open={live !== null} onOpenChange={(open) => !open && onClose()}>
      <DialogContent>
        {phone ? <RenameForm phone={phone} onClose={onClose} /> : null}
      </DialogContent>
    </Dialog>
  );
}

/** Mounted with the sheet, so it starts with the name of today, selected. */
function RenameForm({ phone, onClose }: { phone: Phone; onClose: () => void }) {
  const { t } = useTranslation();
  const model = usePhoneModel(phone.modelId);
  const [name, setName] = useState(phone.name);
  const trimmed = name.trim();

  const submit = (event: FormEvent) => {
    event.preventDefault();
    onClose();
    if (trimmed !== phone.name) void renameTo(phone, trimmed);
  };

  return (
    <form onSubmit={submit} className="flex flex-col gap-4">
      <DialogHeader>
        <DialogTitle>{t("phones.rename.title")}</DialogTitle>
        <DialogDescription className="sr-only">
          {t("phones.rename.body")}
        </DialogDescription>
      </DialogHeader>
      <Input
        autoFocus
        name="name"
        value={name}
        maxLength={MAX_NAME_CHARS}
        // Without a name of its own it has that of the model.
        placeholder={model?.name}
        aria-label={t("phones.rename.field")}
        onFocus={(event) => event.target.select()}
        onChange={(event) => setName(event.target.value)}
      />
      <DialogFooter className="flex-col-reverse items-stretch">
        <Pill tone="ghost" className="h-11 w-full" onClick={onClose}>
          {t("common.buttons.cancel")}
        </Pill>
        <Pill type="submit" tone="solid" size="lg" className="w-full">
          {t("phones.rename.save")}
        </Pill>
      </DialogFooter>
    </form>
  );
}
