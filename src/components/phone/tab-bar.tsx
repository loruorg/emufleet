"use client";

import { useTranslation } from "react-i18next";

import { Apps, Connect, PhonesMark, Plus, Settings } from "@/components/icons";
import { TABS, type TabId, useShell } from "@/components/shell/shell-context";
import { cn } from "@/lib/utils";

const TAB_ICON: Record<Exclude<TabId, "create">, typeof Apps> = {
  apps: Apps,
  phones: PhonesMark,
  connect: Connect,
  settings: Settings,
};

/**
 * Five places, one bar. Apps come first. Add sits in the middle as the one
 * solid control: a new app or a new phone. The marker over the active tab
 * moves on a CSS transform transition, so it is always where the tab is even
 * if no frame runs.
 */
export function TabBar() {
  const { t } = useTranslation();
  const { tab, setTab } = useShell();
  const index = TABS.indexOf(tab);

  return (
    <nav
      aria-label={t("phone.tabs.label")}
      className="tab-bar absolute inset-x-0 bottom-0 z-30 grid grid-cols-5 px-1"
    >
      <span
        aria-hidden="true"
        className="tab-marker"
        data-hidden={tab === "create"}
        style={{ "--tab": index } as React.CSSProperties}
      >
        <span className="bg-ink mx-auto block h-[3px] w-6 rounded-b-full" />
      </span>
      {TABS.map((id) => {
        const active = id === tab;
        if (id === "create") {
          return (
            <div key={id} className="grid place-items-center">
              <button
                type="button"
                onClick={() => setTab(id)}
                aria-label={
                  active ? t("phone.tabs.closeCreate") : t("phone.tabs.create")
                }
                aria-current={active ? "page" : undefined}
                data-active={active}
                className="tab-create bg-ink text-ground hover:bg-signal grid size-12 place-items-center rounded-full"
              >
                <Plus className="size-6" weight={2} />
              </button>
            </div>
          );
        }
        const Glyph = TAB_ICON[id];
        return (
          <button
            key={id}
            type="button"
            onClick={() => setTab(id)}
            aria-current={active ? "page" : undefined}
            className={cn(
              "tab-button relative flex flex-col items-center justify-center gap-1 pt-1",
              active ? "text-ink" : "text-muted hover:text-ink",
            )}
          >
            <Glyph className="size-[22px]" weight={active ? 2 : 1.7} />
            <span className="text-[0.6875rem] leading-none font-medium">
              {t(`phone.tabs.${id}`)}
            </span>
          </button>
        );
      })}
    </nav>
  );
}
