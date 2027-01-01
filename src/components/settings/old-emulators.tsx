"use client";

import { invoke } from "@tauri-apps/api/core";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { Pill } from "@/components/phone/screen";
import { askConfirm } from "@/components/shell/confirm";
import { formatBytes } from "@/lib/format";
import { messageOf } from "@/lib/message";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import type { OldEmulators } from "@/types/storage";

/**
 * What emulators of an earlier version left on the disk, and the only way to
 * delete it. Nothing shows on a computer that never had one.
 */
export function OldEmulatorsRow() {
  const { t } = useTranslation();
  const [found, setFound] = useState<OldEmulators | null>(null);
  const [deleting, setDeleting] = useState(false);

  useEffect(() => {
    let live = true;
    invoke<OldEmulators | null>("old_emulators")
      .then((answer) => {
        if (live) setFound(answer);
      })
      // Without an answer there is nothing to offer.
      .catch(() => {});
    return () => {
      live = false;
    };
  }, []);

  if (!found) return null;
  const size = formatBytes(found.bytes);

  const show = () =>
    revealItemInDir(found.folder).catch((failure) =>
      showErrorToast(t("settings.storage.revealFailed"), messageOf(failure)),
    );

  const remove = async () => {
    const confirmed = await askConfirm({
      title: t("settings.oldEmulators.question"),
      body: t("settings.oldEmulators.body", { size }),
      action: t("settings.oldEmulators.delete"),
      destructive: true,
    });
    if (!confirmed) return;
    setDeleting(true);
    try {
      await invoke("delete_old_emulators");
      setFound(null);
      showSuccessToast(t("settings.oldEmulators.done", { size }));
    } catch (failure) {
      showErrorToast(t("settings.oldEmulators.failed"), messageOf(failure));
    } finally {
      setDeleting(false);
    }
  };

  return (
    <div className="group-row flex flex-wrap items-center gap-x-3 gap-y-2.5 px-4 py-3">
      <span className="min-w-40 flex-1">
        <span className="text-ink block text-base leading-5 text-pretty">
          {t("settings.oldEmulators.title")}
        </span>
        <span className="font-data text-muted mt-1 block text-xs">{size}</span>
      </span>
      <span className="flex gap-2">
        <Pill size="sm" disabled={deleting} onClick={() => void show()}>
          {t("settings.oldEmulators.show")}
        </Pill>
        <Pill
          size="sm"
          data-destructive=""
          disabled={deleting}
          aria-busy={deleting || undefined}
          onClick={() => void remove()}
        >
          {deleting
            ? t("settings.oldEmulators.deleting")
            : t("settings.oldEmulators.delete")}
        </Pill>
      </span>
    </div>
  );
}
