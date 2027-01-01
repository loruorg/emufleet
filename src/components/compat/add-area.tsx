"use client";

import { openUrl } from "@tauri-apps/plugin-opener";
import { useTranslation } from "react-i18next";

import { addFiles, chooseApps } from "@/components/compat/actions";
import { EmptyIcon } from "@/components/compat/app-icon";
import { FirstAppNote } from "@/components/compat/first-app-note";
import { Plus } from "@/components/icons";
import { messageOf } from "@/hooks/use-fleet";
import { usePhones, useShownPhone } from "@/hooks/use-phones";
import { showErrorToast } from "@/lib/toast-utils";

const FREE_APPS = "https://f-droid.org";

/**
 * The place for an Android app: files can be dropped here (and anywhere else
 * on the window), and a press opens the file dialog.
 */
export function AddArea({ onAdd }: { onAdd?: () => void }) {
  const { t } = useTranslation();
  const phone = useShownPhone();
  const hasMore = usePhones().length > 1;

  const choose = async () => {
    const paths = await chooseApps();
    if (paths.length === 0) return;
    onAdd?.();
    await addFiles(paths);
  };

  return (
    <div>
      <button
        type="button"
        onClick={() => void choose()}
        className="add-area bg-panel text-ink flex w-full flex-col items-center px-6 py-12 text-center"
      >
        <EmptyIcon className="size-22">
          <Plus className="text-ink size-8" />
        </EmptyIcon>
        <span className="font-display mt-6 text-[1.375rem] leading-7 uppercase">
          {t("compat.add.title")}
        </span>
        <span className="text-muted mt-1.5 max-w-[30ch] text-sm text-pretty">
          {phone && hasMore
            ? t("compat.add.bodyPhone", { name: phone.name })
            : t("compat.add.body")}
        </span>
      </button>
      <p className="text-muted px-3 pt-3 text-center text-xs">
        {t("compat.add.noFile")}{" "}
        <button
          type="button"
          onClick={() =>
            void openUrl(FREE_APPS).catch((cause) =>
              showErrorToast(t("compat.add.linkFailed"), messageOf(cause)),
            )
          }
          className="text-ink -my-2 py-2 font-medium underline underline-offset-4"
        >
          f-droid.org
        </button>
      </p>
      <FirstAppNote className="px-3 pt-4" />
    </div>
  );
}
