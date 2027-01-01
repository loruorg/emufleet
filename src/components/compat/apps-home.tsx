"use client";

import {
  type KeyboardEvent,
  useCallback,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";

import {
  addFiles,
  askRemove,
  chooseApps,
  launchApp,
} from "@/components/compat/actions";
import { AddArea } from "@/components/compat/add-area";
import { AppSheet } from "@/components/compat/app-sheet";
import { AddTile, AppTile, ArrivalTile } from "@/components/compat/app-tile";
import { FirstAppNote } from "@/components/compat/first-app-note";
import { gridColumns, moveInGrid } from "@/components/compat/grid-model";
import { SetupLine } from "@/components/compat/setup-line";
import { Pill, Screen } from "@/components/phone/screen";
import { HomeHead, PhoneSettingsButton } from "@/components/phones/home-head";
import { OtherPhonesApps } from "@/components/phones/other-phones-apps";
import { usePhoneApps } from "@/components/phones/use-phone-apps";
import {
  reloadCompat,
  useCompatArrivals,
  useCompatError,
  useCompatLoading,
  useCompatStatus,
} from "@/hooks/use-compat";
import { useShownPhone } from "@/hooks/use-phones";
import type { CompatApp } from "@/types/compat";

/** The Apps tab: the home screen of one phone, each app one tap from open. */
export function AppsHome() {
  const { t } = useTranslation();
  const phone = useShownPhone();
  const apps = usePhoneApps(phone?.id ?? null);
  const arrivals = useCompatArrivals();
  const loading = useCompatLoading();
  const error = useCompatError();

  return (
    <Screen
      title={phone?.name ?? t("compat.title")}
      hero={phone ? <HomeHead phone={phone} /> : undefined}
      actions={phone ? <PhoneSettingsButton phone={phone} /> : null}
    >
      <SetupLine />
      {error ? (
        <div className="px-5 pb-6">
          <p className="text-ink text-base">{t("compat.unread")}</p>
          <p className="text-muted mt-1 text-sm break-words">{error}</p>
          <Pill className="mt-4" onClick={() => void reloadCompat()}>
            {t("phone.retry")}
          </Pill>
        </div>
      ) : loading ? null : apps.length + arrivals.length === 0 ? (
        <>
          <div className="px-4">
            <AddArea />
          </div>
          {phone ? <OtherPhonesApps phone={phone} /> : null}
        </>
      ) : (
        <>
          <AppGrid apps={apps} />
          <WaitingNote />
        </>
      )}
    </Screen>
  );
}

/** Apps are here, but nothing downloads for them: a tap would start it. */
function WaitingNote() {
  const status = useCompatStatus();
  return status?.setup.state === "running" ? null : (
    <FirstAppNote className="px-8 pt-8" />
  );
}

const ADD = "add";

function AppGrid({ apps }: { apps: CompatApp[] }) {
  const { t } = useTranslation();
  const arrivals = useCompatArrivals();
  const grid = useRef<HTMLUListElement>(null);
  const columns = useColumns(grid, apps);
  const [menuFor, setMenuFor] = useState<string | null>(null);
  // One stop for Tab in the whole grid; the arrows move inside it.
  const [current, setCurrent] = useState<string>(ADD);
  const order = useMemo(() => [...apps.map((app) => app.id), ADD], [apps]);
  const stop = order.includes(current) ? current : order[0];

  const open = useCallback((app: CompatApp) => launchApp(app), []);
  const menu = useCallback((app: CompatApp) => setMenuFor(app.id), []);
  const choose = useCallback(async () => {
    await addFiles(await chooseApps());
  }, []);

  const focus = (id: string | undefined) => {
    if (!id) return;
    setCurrent(id);
    grid.current
      ?.querySelector<HTMLElement>(`[data-grid-item="${CSS.escape(id)}"]`)
      ?.focus();
  };

  const onKeyDown = async (event: KeyboardEvent) => {
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    const at = order.indexOf(stop);
    const next = moveInGrid(event.key, at, order.length, columns);
    if (next !== null) {
      event.preventDefault();
      focus(order[next]);
      return;
    }
    const app = apps[at];
    if (!app) return;
    if (
      event.key === "ContextMenu" ||
      (event.shiftKey && event.key === "F10")
    ) {
      event.preventDefault();
      setMenuFor(app.id);
    } else if (event.key === "Delete" || event.key === "Backspace") {
      event.preventDefault();
      const neighbor = order[at + 1] ?? order[at - 1];
      if (await askRemove(app)) requestAnimationFrame(() => focus(neighbor));
    }
  };

  return (
    <>
      <ul
        ref={grid}
        aria-label={t("compat.title")}
        onKeyDown={(event) => void onKeyDown(event)}
        className="app-grid px-4 pt-1"
        style={{ "--columns": columns } as React.CSSProperties}
      >
        {apps.map((app) => (
          <li key={app.id} className="min-w-0">
            <AppTile
              app={app}
              focusable={stop === app.id}
              onOpen={open}
              onMenu={menu}
              onFocus={setCurrent}
            />
          </li>
        ))}
        {arrivals.map((arrival) => (
          <li key={`arrival-${arrival.key}`} className="min-w-0">
            <ArrivalTile name={arrival.name} />
          </li>
        ))}
        <li className="min-w-0">
          <AddTile
            focusable={stop === ADD}
            onPress={() => void choose()}
            onFocus={() => setCurrent(ADD)}
          />
        </li>
      </ul>
      <AppSheet appId={menuFor} onClose={() => setMenuFor(null)} />
    </>
  );
}

/** The columns for the width and the names that are on screen now. */
function useColumns(
  grid: React.RefObject<HTMLUListElement | null>,
  apps: CompatApp[],
): number {
  const [width, setWidth] = useState(398);
  useLayoutEffect(() => {
    const element = grid.current;
    if (!element) return;
    const measure = () => {
      const style = getComputedStyle(element);
      setWidth(
        element.clientWidth -
          Number.parseFloat(style.paddingLeft) -
          Number.parseFloat(style.paddingRight),
      );
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [grid]);
  return useMemo(
    () =>
      gridColumns(
        width,
        apps.map((app) => app.name),
      ),
    [width, apps],
  );
}
