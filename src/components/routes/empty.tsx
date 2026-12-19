"use client";

import { useTranslation } from "react-i18next";

import { Download, Plus } from "@/components/icons";
import { Group, Pill } from "@/components/phone/screen";
import { ROUTES } from "@/components/routes/model";
import { useShell } from "@/components/shell/shell-context";

/** No routes yet: what a route does, and the two ways to add one. */
export function EmptyRoutes({
  kind,
  onAdd,
}: {
  kind: "proxy" | "vpn";
  onAdd: () => void;
}) {
  const { t } = useTranslation();
  const { push } = useShell();

  return (
    <Group>
      <div className="flex flex-col items-center gap-3 px-5 pt-6 pb-5 text-center">
        <h3 className="font-display text-ink text-base tracking-[0.04em] uppercase">
          {t(`routes.empty.${kind}.title`)}
        </h3>
        <p className="text-muted max-w-[22rem] text-sm text-pretty">
          {t(`routes.empty.${kind}.body`)}
        </p>
        <div className="mt-1 flex flex-wrap justify-center gap-2">
          <Pill tone="solid" onClick={onAdd}>
            <Plus className="size-4" />
            {t(`routes.empty.${kind}.add`)}
          </Pill>
          {kind === "proxy" ? (
            <Pill onClick={() => push(ROUTES.import, { kind })}>
              <Download className="size-4" />
              {t("routes.empty.proxy.import")}
            </Pill>
          ) : null}
        </div>
      </div>
    </Group>
  );
}
