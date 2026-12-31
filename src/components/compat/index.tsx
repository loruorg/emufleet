"use client";

import { useTranslation } from "react-i18next";

import { commands } from "@/components/command-palette/registry";
import { AddHome } from "@/components/compat/add-home";
import { APP_SCREEN, AppScreen } from "@/components/compat/app-screen";
import { AppsHome } from "@/components/compat/apps-home";
import { appCommands } from "@/components/compat/commands";
import { CompatDropHost } from "@/components/compat/drop-host";
import { ProblemSheet } from "@/components/compat/problem-sheet";
import { panes, screens, statusItems } from "@/components/shell/shell-context";
import { useCompatApps } from "@/hooks/use-compat";

/** Everything that apps contribute to the shell: two tabs, a screen, commands. */
export function CompatSurface() {
  const { t } = useTranslation();
  const apps = useCompatApps();

  panes.useRegister(
    [
      {
        id: "apps",
        order: 5,
        icon: "apps",
        label: t("compat.title"),
        screen: true,
        render: () => <AppsHome />,
      },
      {
        id: "create",
        order: 15,
        icon: "plus",
        label: t("compat.add.pane"),
        screen: true,
        render: () => <AddHome />,
      },
    ],
    [t],
  );

  screens.useRegister(
    [
      {
        id: APP_SCREEN,
        title: () => t("compat.menu.details"),
        render: (params) => <AppScreen id={params.id ?? ""} />,
      },
    ],
    [t],
  );

  // A status item is inside the shell, so drops and problems reach its tabs.
  statusItems.useRegister(
    [{ id: "compat.host", order: 31, render: () => <Hosts /> }],
    [],
  );

  commands.useRegister(appCommands(t, apps), [t, apps]);

  return null;
}

function Hosts() {
  return (
    <>
      <CompatDropHost />
      <ProblemSheet />
    </>
  );
}
