"use client";

import { useTranslation } from "react-i18next";

import { Pill } from "@/components/phone/screen";

/** Pinned over the tab bar, so a change never moves the rows under a finger. */
export function ReopenBar({
  text,
  onReopen,
}: {
  text: string;
  onReopen: () => void;
}) {
  const { t } = useTranslation();
  return (
    <div
      role="status"
      className="reopen-bar sticky z-10 px-4 pt-3 pb-3"
      style={{ bottom: "-1.5rem" }}
    >
      <div className="bg-float lip cast flex items-center gap-3 rounded-full py-2 pr-2 pl-5">
        <span className="text-ink min-w-0 flex-1 text-sm text-pretty">
          {text}
        </span>
        <Pill tone="solid" size="sm" onClick={onReopen}>
          {t("compat.options.reopen")}
        </Pill>
      </div>
    </div>
  );
}
