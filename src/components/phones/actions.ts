"use client";

import { toast } from "sonner";

import { askConfirm } from "@/components/shell/confirm";
import {
  asPhoneFailure,
  changePhone,
  createPhone,
  duplicatePhone,
  removePhone,
  renamePhone,
  renewIdentifiers,
  resetPhone,
} from "@/hooks/use-phones";
import i18n from "@/i18n";
import { showSuccessToast } from "@/lib/toast-utils";
import type { Phone, PhoneChanges } from "@/types/phones";

/**
 * What a press on a phone does. A change that the backend refuses is back on
 * screen, and one toast for that phone tells the reason.
 */
export async function attempt<T>(
  name: string,
  work: () => Promise<T>,
): Promise<T | null> {
  try {
    return await work();
  } catch (cause) {
    toast.error(i18n.t("phones.notChanged", { name }), {
      id: `phone-${name}`,
      description: asPhoneFailure(cause).message,
    });
    return null;
  }
}

/** Change values of a phone. They show at once. */
export function change(phone: Phone, device: PhoneChanges): void {
  void attempt(phone.name, () => changePhone(phone.id, device));
}

export async function addPhone(modelId: string): Promise<Phone | null> {
  try {
    return await createPhone(modelId);
  } catch (cause) {
    toast.error(i18n.t("phones.new.failed"), {
      description: asPhoneFailure(cause).message,
    });
    return null;
  }
}

export const renameTo = (phone: Phone, name: string) =>
  attempt(phone.name, () => renamePhone(phone.id, name));

export const makeAnother = (phone: Phone) =>
  attempt(phone.name, () => duplicatePhone(phone.id));

export async function askNewIdentifiers(phone: Phone): Promise<void> {
  const confirmed = await askConfirm({
    title: i18n.t("phones.renew.title", { name: phone.name }),
    body: i18n.t("phones.renew.body"),
    action: i18n.t("phones.renew.action"),
  });
  if (!confirmed) return;
  const done = await attempt(phone.name, async () => {
    await renewIdentifiers(phone.id);
    return true;
  });
  if (done) showSuccessToast(i18n.t("phones.renew.done", { name: phone.name }));
}

export async function askReset(phone: Phone): Promise<void> {
  const confirmed = await askConfirm({
    title: i18n.t("phones.values.resetTitle", { name: phone.name }),
    body: i18n.t("phones.values.resetBody"),
    action: i18n.t("phones.values.resetAction"),
  });
  if (confirmed) await attempt(phone.name, () => resetPhone(phone.id));
}

/** Ask, then remove. Resolves true when the phone is gone. */
export async function askRemovePhone(
  phone: Phone,
  apps: number,
): Promise<boolean> {
  const confirmed = await askConfirm({
    title: i18n.t("phones.remove.title", { name: phone.name }),
    body: i18n.t(apps > 0 ? "phones.remove.body" : "phones.remove.bodyEmpty", {
      count: apps,
    }),
    action: i18n.t("phones.remove.action"),
    destructive: true,
  });
  if (!confirmed) return false;
  return (
    (await attempt(phone.name, async () => {
      await removePhone(phone.id);
      return true;
    })) ?? false
  );
}
