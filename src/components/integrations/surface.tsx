"use client";

import { useTranslation } from "react-i18next";

import { commands } from "@/components/command-palette/registry";
import { requestConnectScreen } from "@/components/connect/requests";
import { ClientsScreen } from "@/components/integrations/clients-screen";
import { ExamplesScreen } from "@/components/integrations/examples-screen";
import { INTEGRATIONS } from "@/components/integrations/navigation";
import { screens } from "@/components/shell/shell-context";

/**
 * Everything the integrations contribute to the shell: the AI clients and
 * API examples screens, pushed from the Connect tab, and their palette
 * commands. The entry group on the Connect screen is `IntegrationsEntry`.
 */
export function IntegrationsSurface() {
  const { t } = useTranslation();

  screens.useRegister(
    [
      {
        id: INTEGRATIONS.clients,
        title: () => t("integrations.clients.title"),
        render: () => <ClientsScreen />,
      },
      {
        id: INTEGRATIONS.examples,
        title: () => t("integrations.examples.title"),
        render: () => <ExamplesScreen />,
      },
    ],
    [t],
  );

  commands.useRegister(
    [
      {
        id: "integrations.clients",
        group: "system",
        icon: "connect",
        title: t("integrations.commands.clients"),
        keywords: t("integrations.commands.clientsKeywords").split(" "),
        run: (ctx) => {
          requestConnectScreen(INTEGRATIONS.clients);
          ctx.setPane("connect");
          ctx.close();
        },
      },
      {
        id: "integrations.examples",
        group: "system",
        icon: "terminal",
        title: t("integrations.commands.examples"),
        keywords: t("integrations.commands.examplesKeywords").split(" "),
        run: (ctx) => {
          requestConnectScreen(INTEGRATIONS.examples);
          ctx.setPane("connect");
          ctx.close();
        },
      },
    ],
    [t],
  );

  return null;
}
