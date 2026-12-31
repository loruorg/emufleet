"use client";

import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { type ReactNode, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { Close, Folder } from "@/components/icons";
import { chooseHostPath } from "@/components/inspector/apps/dialogs";
import { Pill, RoundButton } from "@/components/phone/screen";
import { messageOf } from "@/hooks/use-fleet";
import { useFolderDrop } from "@/lib/file-drop-claim";
import { showErrorToast } from "@/lib/toast-utils";
import { cn } from "@/lib/utils";

interface FolderFieldProps {
  /** The full path of the folder, or null when there is none. */
  value: string | null;
  /** A rejected promise shows its message and leaves the value as it is. */
  onChange: (path: string | null) => void | Promise<void>;
  /**
   * One line under the name, only when there is something to tell. A function
   * gets the call that opens the system's dialog, for a button in the note.
   */
  note?: ReactNode | ((choose: () => void) => ReactNode);
  disabled?: boolean;
}

/**
 * One row for a folder of this computer: choose it, drop it on the row, show
 * it, remove it. Put it inside a `Group` or `Rows`.
 */
export function FolderField({
  value,
  onChange,
  note,
  disabled = false,
}: FolderFieldProps) {
  const { t } = useTranslation();
  const row = useRef<HTMLDivElement>(null);
  const [over, setOver] = useState(false);
  const [busy, setBusy] = useState(false);
  const locked = disabled || busy;

  const change = async (next: string | null) => {
    if (next === value) return;
    setBusy(true);
    try {
      await onChange(next);
    } catch (failure) {
      showErrorToast(t("folder.changeFailed"), messageOf(failure));
    } finally {
      setBusy(false);
    }
  };

  const choose = async () => {
    try {
      const picked = await chooseHostPath(t("folder.chooseTitle"), true);
      if (picked !== null) await change(picked);
    } catch (failure) {
      showErrorToast(t("folder.changeFailed"), messageOf(failure));
    }
  };

  useFolderDrop(row, !locked, {
    onOver: setOver,
    onDrop: (path) => void change(path),
  });

  const told = typeof note === "function" ? note(() => void choose()) : note;
  const name = value === null ? "" : folderName(value);
  const show = t(`folder.show.${fileManager()}`, { name });

  return (
    <div
      ref={row}
      data-over={over || undefined}
      className={cn(
        "group-row flex min-h-12 w-full items-start gap-3 px-4 py-1.5",
        over && "bg-raised",
      )}
    >
      <Folder className="text-ink mx-1 my-2 size-5 shrink-0" />
      <div className="min-w-0 flex-1 py-1.5">
        {value === null ? (
          <span className="text-ink block text-base leading-6">
            {t("folder.label")}
          </span>
        ) : (
          <button
            type="button"
            title={value}
            aria-label={show}
            onClick={() =>
              void revealItemInDir(value).catch((failure) =>
                showErrorToast(t("folder.showFailed"), messageOf(failure)),
              )
            }
            className="text-ink block min-h-6 max-w-full truncate text-left text-base leading-6 underline-offset-4 hover:underline"
          >
            {name}
          </button>
        )}
        {told ? (
          <div className="text-muted mt-0.5 text-xs leading-4 text-pretty">
            {told}
          </div>
        ) : null}
      </div>
      {value === null ? (
        <Pill
          size="sm"
          disabled={locked}
          onClick={() => void choose()}
          className="my-0.5"
        >
          {t("folder.choose")}
        </Pill>
      ) : (
        <RoundButton
          label={t("folder.remove", { name })}
          disabled={locked}
          onClick={() => void change(null)}
          className="text-muted hover:text-ink -mr-2 shrink-0 disabled:opacity-(--disabled)"
        >
          <Close className="size-4" />
        </RoundButton>
      )}
    </div>
  );
}

/** The last part of a path, or the path itself for the root of a disk. */
export function folderName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;
}

function fileManager(): "finder" | "explorer" | "other" {
  if (typeof navigator === "undefined") return "other";
  if (/Mac/.test(navigator.userAgent)) return "finder";
  if (/Windows/.test(navigator.userAgent)) return "explorer";
  return "other";
}
