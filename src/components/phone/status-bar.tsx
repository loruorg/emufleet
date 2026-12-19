"use client";

import { useTranslation } from "react-i18next";

import { Logo, Search } from "@/components/icons";
import { DownloadRing } from "@/components/phone/download-ring";
import { statusItems, useShell } from "@/components/shell/shell-context";
import { SurfaceBoundary } from "@/components/shell/surface-boundary";
import { shortcutLabel } from "@/lib/format";

/**
 * The top band, where a phone keeps its clock and radios. Here it keeps the
 * mark, the compact readouts surfaces register in `statusItems` (the local
 * API), the download ring, and the search door. The whole band drags the
 * window.
 */
export function StatusBar() {
  const { t } = useTranslation();
  const { openPalette } = useShell();
  const items = statusItems.useEntries();

  return (
    <div
      data-tauri-drag-region
      className="phone-status bg-ground relative z-40 flex shrink-0 items-center gap-2"
    >
      <span
        data-tauri-drag-region
        className="text-ink flex items-center gap-2"
        title={t("shell.appName")}
      >
        <Logo className="size-[18px]" />
        <span
          data-tauri-drag-region
          className="font-display text-xs tracking-[0.14em] uppercase"
        >
          {t("shell.appName")}
        </span>
      </span>
      <span data-tauri-drag-region className="min-w-0 flex-1 self-stretch" />
      <div className="flex items-center gap-1">
        {items.map((item) => (
          <SurfaceBoundary key={item.id} label={item.id} compact>
            {item.render()}
          </SurfaceBoundary>
        ))}
        <DownloadRing />
      </div>
      <button
        type="button"
        onClick={() => openPalette()}
        aria-label={t("phone.search")}
        title={t("phone.searchHint", { shortcut: shortcutLabel("k") })}
        className="pill text-ink hover:bg-raised grid size-8 place-items-center rounded-full"
      >
        <Search className="size-[18px]" />
      </button>
    </div>
  );
}
