"use client";

import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";

import { Connect, Terminal } from "@/components/icons";
import { INTEGRATIONS } from "@/components/integrations/navigation";
import { useIntegrations } from "@/components/integrations/use-integrations";
import { Group, Row } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import { integrationState } from "@/types/integrations";

/** Changes the backend makes on its own, after the API changed. */
const AUTOMATIC = new Set(["token", "port", "enabled", "bridge", "started"]);

/**
 * The integrations group on the Connect screen: the AI clients screen and the
 * API examples. It also reports the client updates that follow a new token,
 * port or app start.
 */
export function IntegrationsEntry() {
  const { t } = useTranslation();
  const { push } = useShell();
  const { clients, lastChange } = useIntegrations();
  const reported = useRef<typeof lastChange>(null);

  useEffect(() => {
    if (!lastChange || reported.current === lastChange) return;
    reported.current = lastChange;
    if (!AUTOMATIC.has(lastChange.reason)) return;
    if (lastChange.updated.length > 0) {
      showSuccessToast(
        t("integrations.clients.autoUpdated", {
          count: lastChange.updated.length,
        }),
      );
    }
    if (lastChange.failed.length > 0) {
      showErrorToast(
        t("integrations.clients.autoFailed", {
          names: lastChange.failed.map((failure) => failure.name).join(", "),
        }),
        lastChange.failed.map((failure) => failure.error).join(" "),
      );
    }
  }, [lastChange, t]);

  const found = clients?.filter((c) => c.detected || c.connected) ?? [];
  const added = found.filter((c) => integrationState(c) === "added").length;
  const stale = found.filter((c) => integrationState(c) === "stale").length;

  const description =
    clients === null
      ? t("integrations.entry.clientsLoading")
      : found.length === 0
        ? t("integrations.entry.clientsNoneFound")
        : t("integrations.entry.clientsCount", {
            added,
            found: found.length,
          });

  return (
    <Group
      title={t("integrations.entry.title")}
      footer={t("integrations.entry.footer")}
    >
      <Row
        icon={<Connect className="size-5" />}
        label={t("integrations.entry.clients")}
        description={description}
        detail={
          stale > 0
            ? t("integrations.entry.stale", { count: stale })
            : undefined
        }
        numeric={false}
        onPress={() => push(INTEGRATIONS.clients)}
      />
      <Row
        icon={<Terminal className="size-5" />}
        label={t("integrations.entry.examples")}
        description={t("integrations.entry.examplesDescription")}
        onPress={() => push(INTEGRATIONS.examples)}
      />
    </Group>
  );
}
