"use client";

import { useTranslation } from "react-i18next";

import { AppsHome } from "@/components/compat/apps-home";
import { panes } from "@/components/shell/shell-context";

/** Everything the Apps tab contributes to the shell. */
export function CompatSurface() {
  const { t } = useTranslation();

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
    ],
    [t],
  );

  return null;
}
