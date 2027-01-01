"use client";

import { useState } from "react";
import { useTranslation } from "react-i18next";

import { Chevron, Plus, Settings } from "@/components/icons";
import { RoundButton, Row, SelectMark } from "@/components/phone/screen";
import { EmptyFront, PhoneFront } from "@/components/phones/front";
import { modelLine } from "@/components/phones/names";
import { PHONE_SCREENS } from "@/components/phones/screens";
import { usePhoneApps } from "@/components/phones/use-phone-apps";
import { useShell } from "@/components/shell/shell-context";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { choosePhone, usePhoneModel, usePhones } from "@/hooks/use-phones";
import type { Phone } from "@/types/phones";

/**
 * The head of the Apps tab: the phone that the apps below are on. A press on
 * its name changes the phone.
 */
export function HomeHead({ phone }: { phone: Phone }) {
  const { t } = useTranslation();
  const model = usePhoneModel(phone.modelId);
  const [choosing, setChoosing] = useState(false);
  const line = modelLine(model, phone);

  return (
    <div className="px-3 pb-5">
      <button
        type="button"
        aria-haspopup="dialog"
        onClick={() => setChoosing(true)}
        className="head-phone flex w-full min-w-0 items-center gap-3.5 rounded-lg p-2 text-left"
      >
        <PhoneFront model={model} height={56} width={56} />
        <span className="min-w-0 flex-1">
          <span className="flex items-center gap-1.5">
            <span
              data-screen-title=""
              tabIndex={-1}
              dir="auto"
              className="font-display text-ink min-w-0 text-[1.375rem] leading-7 break-words uppercase"
            >
              {phone.name}
            </span>
            <Chevron className="text-muted size-5 shrink-0" />
          </span>
          {line ? (
            <span className="text-muted block text-sm break-words">{line}</span>
          ) : null}
          <span className="sr-only">{t("phones.switch")}</span>
        </span>
      </button>
      <PhoneSwitcher
        open={choosing}
        shown={phone.id}
        onClose={() => setChoosing(false)}
      />
    </div>
  );
}

/** The way to everything that the shown phone can be. */
export function PhoneSettingsButton({ phone }: { phone: Phone }) {
  const { t } = useTranslation();
  const { push } = useShell();
  return (
    <RoundButton
      label={t("phones.settings")}
      onClick={() => push(PHONE_SCREENS.phone, { id: phone.id })}
    >
      <Settings className="size-5" />
    </RoundButton>
  );
}

function PhoneSwitcher({
  open,
  shown,
  onClose,
}: {
  open: boolean;
  shown: string;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const { show } = useShell();
  const phones = usePhones();
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{t("phones.title")}</DialogTitle>
          <DialogDescription className="sr-only">
            {t("phones.switchBody")}
          </DialogDescription>
        </DialogHeader>
        <div className="-mx-4 flex min-h-0 flex-col overflow-y-auto">
          {phones.map((phone) => (
            <PhoneRow
              key={phone.id}
              phone={phone}
              onPress={() => {
                onClose();
                choosePhone(phone.id);
              }}
            >
              {phone.id === shown ? <SelectMark on /> : null}
            </PhoneRow>
          ))}
          <Row
            icon={
              <EmptyFront height={46}>
                <Plus className="text-ink size-3.5" />
              </EmptyFront>
            }
            label={t("phones.new.action")}
            className="model-row"
            chevron={false}
            onPress={() => {
              onClose();
              show("phones", PHONE_SCREENS.new);
            }}
          />
        </div>
      </DialogContent>
    </Dialog>
  );
}

/** One phone in a list: its front, its name and what is on it. */
export function PhoneRow({
  phone,
  disabled,
  onPress,
  description,
  children,
}: {
  phone: Phone;
  disabled?: boolean;
  onPress?: () => void;
  /** In place of the model and the number of apps. */
  description?: string;
  children?: React.ReactNode;
}) {
  const { t } = useTranslation();
  const model = usePhoneModel(phone.modelId);
  const apps = usePhoneApps(phone.id);
  return (
    <Row
      icon={<PhoneFront model={model} height={46} width={38} />}
      label={
        <span dir="auto" className="break-words">
          {phone.name}
        </span>
      }
      description={
        description ??
        [modelLine(model, phone), t("phones.apps", { count: apps.length })]
          .filter(Boolean)
          .join(", ")
      }
      className="model-row"
      chevron={false}
      disabled={disabled}
      onPress={onPress}
    >
      {children}
    </Row>
  );
}
