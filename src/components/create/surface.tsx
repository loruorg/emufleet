"use client";

import { useTranslation } from "react-i18next";

import { commands } from "@/components/command-palette/registry";
import { STEP_SCREEN } from "@/components/create/flow";
import { DetailsStep } from "@/components/create/step-details";
import { FormStep } from "@/components/create/step-form";
import { ModelStep } from "@/components/create/step-model";
import { VersionStep } from "@/components/create/step-version";
import { screens } from "@/components/shell/shell-context";

/**
 * Everything device creation contributes to the shell: its four steps as
 * screens over the root of the Add tab, and one palette command. Nothing here
 * edits a shell file; the registries are the contract.
 */
export function CreateSurface() {
  const { t } = useTranslation();

  screens.useRegister(
    [
      {
        id: STEP_SCREEN.form,
        title: () => t("create.title"),
        render: (params) => <FormStep serial={params.n ?? ""} />,
      },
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
          ctx.show("create", STEP_SCREEN.form);
          ctx.close();
        },
      },
    ],
    [t],
  );

  return null;
}
