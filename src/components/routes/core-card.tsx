"use client";

import { useTranslation } from "react-i18next";

import { Download } from "@/components/icons";
import { Group, Pill } from "@/components/phone/screen";
import { coreMissing, installCore, useEgress } from "@/components/routes/store";
import { Failed, Note } from "@/components/settings/primitives";
import { Meter } from "@/components/ui/states";
import { formatBytes } from "@/lib/format";
import { showSuccessToast } from "@/lib/toast-utils";

/**
 * VLESS, VMess and Trojan proxies run through the Xray core, which is not
 * shipped with the app. When a saved proxy needs it and it is missing, this
 * card offers the one download and shows its bytes as they land.
 */
export function CoreCard() {
  const { t } = useTranslation();
  const egress = useEgress();
  if (!coreMissing(egress) && !egress.coreInstalling) return null;

  const progress = egress.coreProgress;
  const fraction =
    progress?.total && progress.total > 0
      ? progress.received / progress.total
      : null;

  return (
    <Group title={t("routes.core.title")}>
      <div className="flex flex-col gap-3 p-4">
        <p className="text-ink text-sm text-pretty">{t("routes.core.body")}</p>
        {egress.coreInstalling ? (
          <div className="flex flex-col gap-2" aria-live="polite">
            <Meter
              value={fraction}
              height={6}
              label={t("routes.core.downloading")}
            />
            <p className="font-data text-muted text-xs">
              {progress
                ? progress.total
                  ? t("routes.core.progress", {
                      received: formatBytes(progress.received),
                      total: formatBytes(progress.total),
                    })
                  : formatBytes(progress.received)
                : t("routes.core.starting")}
            </p>
          </div>
        ) : null}
        {egress.coreError && !egress.coreInstalling ? (
          <Failed title={t("routes.core.failed")} detail={egress.coreError} />
        ) : null}
        <Note>{t("routes.core.note")}</Note>
        <Pill
          className="self-start"
          disabled={egress.coreInstalling}
          aria-busy={egress.coreInstalling || undefined}
          onClick={() =>
            void installCore().then((core) => {
              if (core?.installed) {
                showSuccessToast(
                  core.version
                    ? t("routes.core.doneVersion", { version: core.version })
                    : t("routes.core.done"),
                );
              }
            })
          }
        >
          <Download className="size-4" />
          {egress.coreInstalling
            ? t("routes.core.downloading")
            : egress.coreError
              ? t("routes.core.retry")
              : t("routes.core.install")}
        </Pill>
      </div>
    </Group>
  );
}
