"use client";

import { useState } from "react";
import { useTranslation } from "react-i18next";

import { putOnPhone } from "@/components/compat/actions";
import { BusyRing } from "@/components/compat/app-icon";
import { Back, Plus } from "@/components/icons";
import { RoundButton, Row, SelectMark } from "@/components/phone/screen";
import { EmptyFront } from "@/components/phones/front";
import { PhoneRow } from "@/components/phones/home-head";
import {
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useCompatApps } from "@/hooks/use-compat";
import { usePhones } from "@/hooks/use-phones";
import type { CompatApp } from "@/types/compat";

const NEW = "new";

/**
 * The other phones, one press for each. The list stays open, so an app goes to
 * three phones with three presses.
 */
export function PutOnPhones({
  app,
  onBack,
  onRefused,
}: {
  app: CompatApp;
  onBack: () => void;
  /** It did not go there, and another sheet says why. */
  onRefused: () => void;
}) {
  const { t } = useTranslation();
  const phones = usePhones();
  const apps = useCompatApps();
  const [busy, setBusy] = useState<ReadonlySet<string>>(new Set());
  const has = new Set(
    apps
      .filter((entry) => entry.package === app.package)
      .map((entry) => entry.phoneId),
  );

  const put = async (key: string, phoneId: string | null) => {
    setBusy((old) => new Set(old).add(key));
    if (!(await putOnPhone(app, phoneId))) onRefused();
    setBusy((old) => {
      const next = new Set(old);
      next.delete(key);
      return next;
    });
  };
  const ring = (
    <span className="relative block size-5">
      <BusyRing />
    </span>
  );

  return (
    <>
      <DialogHeader className="flex-row items-center gap-1">
        <RoundButton
          label={t("phone.back")}
          className="-ml-2 shrink-0"
          onClick={onBack}
        >
          <Back className="size-5" />
        </RoundButton>
        <span className="min-w-0">
          <DialogTitle className="line-clamp-2 break-words">
            {t("compat.put.title", { name: app.name })}
          </DialogTitle>
          <DialogDescription className="mt-0.5">
            {t("compat.put.body")}
          </DialogDescription>
        </span>
      </DialogHeader>
      <div className="-mx-4 flex min-h-0 flex-col overflow-y-auto">
        {phones.map((phone) => (
          <PhoneRow
            key={phone.id}
            phone={phone}
            disabled={has.has(phone.id) || busy.has(phone.id)}
            onPress={() => void put(phone.id, phone.id)}
          >
            {busy.has(phone.id) ? (
              ring
            ) : has.has(phone.id) ? (
              <SelectMark on />
            ) : (
              <Plus className="text-muted size-5 shrink-0" />
            )}
          </PhoneRow>
        ))}
        <Row
          icon={
            <EmptyFront height={46}>
              <Plus className="text-ink size-3.5" />
            </EmptyFront>
          }
          label={t("compat.put.fresh")}
          className="model-row"
          chevron={false}
          disabled={busy.has(NEW)}
          onPress={() => void put(NEW, null)}
        >
          {busy.has(NEW) ? ring : null}
        </Row>
      </div>
    </>
  );
}
