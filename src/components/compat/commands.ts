import type { TFunction } from "i18next";

import type { CommandEntry } from "@/components/command-palette/registry";
import { addFiles, launchApp } from "@/components/compat/actions";
import { chooseApks } from "@/components/inspector/apps/dialogs";
import { closeAllApps } from "@/hooks/use-compat";
import type { CompatApp } from "@/types/compat";

/** Open each app by its name, add one, close them all. */
export function appCommands(
  t: TFunction,
  apps: readonly CompatApp[],
): CommandEntry[] {
  const open = apps.some((app) => app.state !== "stopped");
  return [
    ...apps.map(
      (app, index): CommandEntry => ({
        id: `compat.open.${app.id}`,
        group: "apps",
        icon: "play",
        order: index,
        title: t("compat.commands.open", { name: app.name }),
        keywords: [app.package],
        run: (ctx) => {
          ctx.close();
          launchApp(app, (id) => {
            ctx.select(id);
            ctx.show("fleet", "device", { id });
          });
        },
      }),
    ),
    {
      id: "compat.add",
      group: "apps",
      icon: "plus",
      order: 900,
      title: t("compat.add.action"),
      keywords: t("compat.commands.addKeywords").split(" "),
      run: async (ctx) => {
        ctx.close();
        const paths = await chooseApks(t("compat.add.choose"));
        if (paths.length === 0) return;
        ctx.setPane("apps");
        await addFiles(paths);
      },
    },
    {
      id: "compat.closeAll",
      group: "apps",
      icon: "stop",
      order: 901,
      title: t("compat.commands.closeAll"),
      keywords: t("compat.commands.closeKeywords").split(" "),
      enabled: () => open,
      run: (ctx) => {
        ctx.close();
        void closeAllApps();
      },
    },
  ];
}
