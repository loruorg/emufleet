"use client";

import { useTranslation } from "react-i18next";

import { isListed, type Phone } from "@/types/phones";

/** Apps do not get this yet. Said once for a whole screen, and only when true. */
export function UnseenNote({ phone, path }: { phone: Phone; path: string }) {
  const { t } = useTranslation();
  return isListed(phone.unseen, path) ? (
    <p className="text-muted -mt-2 px-5 pb-4 text-sm">{t("phones.unseen")}</p>
  ) : null;
}
