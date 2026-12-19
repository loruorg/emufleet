"use client";

import { useTranslation } from "react-i18next";

import { openEditor, toggleControls } from "@/components/keymap/store";
import type { Keymap } from "@/components/keymap/use-keymap";
import { Pill } from "@/components/phone/screen";
import { isMacPlatform } from "@/lib/format";

/**
 * Game controls under the screen: on and off, the editor, and what is in
 * play. Shown while the device runs and the editor is closed.
 */
export function GameBar({
  deviceId,
  keymap,
}: {
  deviceId: string;
  keymap: Keymap;
}) {
  const { t } = useTranslation();
  const shortcut = isMacPlatform() ? "⌘G" : "Ctrl+G";
  const status = !keymap.on
    ? t("keymap.bar.shortcut", { key: shortcut })
    : keymap.profile
      ? t("keymap.bar.playing", { name: keymap.profile.name })
      : keymap.package
        ? t("keymap.bar.noProfileFor", { package: keymap.package })
        : t("keymap.bar.noProfile");

  return (
    <div
      role="group"
      aria-label={t("keymap.bar.label")}
      className="flex w-full max-w-[26rem] flex-col items-center gap-1.5"
    >
      <div className="flex items-center gap-1.5">
        <Pill
          size="sm"
          tone={keymap.on ? "solid" : "soft"}
          aria-pressed={keymap.on}
          aria-keyshortcuts={isMacPlatform() ? "Meta+G" : "Control+G"}
          onClick={() => toggleControls(deviceId)}
        >
          {keymap.on ? t("keymap.bar.on") : t("keymap.bar.off")}
        </Pill>
        <Pill size="sm" tone="ghost" onClick={() => openEditor(deviceId)}>
          {t("keymap.bar.edit")}
        </Pill>
      </div>
      <p className="text-muted max-w-full truncate text-center text-xs">
        {status}
      </p>
    </div>
  );
}
