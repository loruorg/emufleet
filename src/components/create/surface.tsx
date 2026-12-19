"use client";

import { useTranslation } from "react-i18next";

import { commands } from "@/components/command-palette/registry";
import { STEP_SCREEN } from "@/components/create/flow";
import { DetailsStep } from "@/components/create/step-details";
import { FormStep } from "@/components/create/step-form";
import { ModelStep } from "@/components/create/step-model";
import { VersionStep } from "@/components/create/step-version";
import { panes, screens } from "@/components/shell/shell-context";

/** The pane id the tab bar and the palette both address this surface by. */
export const CREATE_PANE = "create";

/**
 * Everything device creation contributes to the shell: the create tab's root
 * (step 1), the three later steps as pushable screens, and one palette
 * command. Nothing here edits a shell file; the registries are the contract.
 */
export function CreateSurface() {
  const { t } = useTranslation();

  panes.useRegister(
    [
      {
        id: CREATE_PANE,
        order: 15,
        icon: "plus",
        label: t("create.pane"),
        screen: true,
        render: () => <FormStep />,
      },
    ],
    [t],
  );

  screens.useRegister(
    [
      {
        id: STEP_SCREEN.model,
        title: () => t("create.steps.model"),
        render: (params) => <ModelStep serial={params.n ?? ""} />,
      },
      {
        id: STEP_SCREEN.version,
        title: () => t("create.steps.version"),
        render: (params) => <VersionStep serial={params.n ?? ""} />,
      },
      {
        id: STEP_SCREEN.details,
        title: () => t("create.steps.details"),
        render: (params) => <DetailsStep serial={params.n ?? ""} />,
      },
    ],
    [t],
  );

  commands.useRegister(
    [
      {
        id: "fleet.create",
        group: "fleet",
        order: 5,
        icon: "plus",
        title: t("create.command"),
        keywords: t("create.commandKeywords").split(" "),
        run: (ctx) => {
          ctx.setPane(CREATE_PANE);
          ctx.close();
        },
      },
    ],
    [t],
  );

  return null;
}
