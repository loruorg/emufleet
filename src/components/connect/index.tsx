"use client";

import { useEffect } from "react";
import { useTranslation } from "react-i18next";

import { commands } from "@/components/command-palette/registry";
import { ConnectScreen } from "@/components/connect/connect-screen";
import { useApi } from "@/components/connect/use-api";
import { Connect } from "@/components/icons";
import { panes, statusItems, useShell } from "@/components/shell/shell-context";

/** The Connect tab, its status-bar mark, and its palette entries. */
export function ConnectSurface() {
  const { t } = useTranslation();

  panes.useRegister(
    [
      {
        id: "connect",
        order: 40,
        icon: "connect",
        label: t("connect.title"),
        screen: true,
        render: () => <ConnectScreen />,
      },
    ],
    [t],
  );

  statusItems.useRegister(
    [{ id: "connect.live", order: 10, render: () => <LiveMark /> }],
    [],
  );

  commands.useRegister(
    [
      {
        id: "connect.open",
        group: "system",
        icon: "connect",
        title: t("connect.command"),
        keywords: t("connect.commandKeywords").split(" "),
        run: (ctx) => {
          ctx.setPane("connect");
          ctx.close();
        },
      },
    ],
    [t],
  );

  return null;
}

/** A plug in the status bar while the local API is serving. */
function LiveMark() {
  const { t } = useTranslation();
  const { setTab, refresh } = useShell();
  const api = useApi();
  const { last, pulse } = api;

  // A request can create, start, stop or delete a device, and the backend
  // sends no device event for it. Anything that is not a read re-reads the
  // fleet, so the stage and the lists follow what an agent did.
  useEffect(() => {
    if (pulse > 0 && last && last.method !== "GET" && last.status < 400) {
      void refresh();
    }
  }, [pulse, last, refresh]);

  if (!api.status?.running) return null;
  return (
    <button
      type="button"
      onClick={() => setTab("connect")}
      aria-label={t("connect.liveMark", { port: api.status.port })}
      title={t("connect.liveMark", { port: api.status.port })}
      className="pill text-ink hover:bg-raised grid size-8 place-items-center rounded-full"
    >
      <Connect className="size-[18px]" />
    </button>
  );
}
