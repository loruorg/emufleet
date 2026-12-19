"use client";

import { useTranslation } from "react-i18next";

import { Group, Row } from "@/components/phone/screen";
import { ProxyGlyph, VpnGlyph } from "@/components/routes/marks";
import { ROUTES } from "@/components/routes/model";
import { runOver, useEgress } from "@/components/routes/store";
import { useShell } from "@/components/shell/shell-context";
import type { RouteEntry } from "@/types/egress";

/**
 * The routes group on the Connect and Settings screens: proxies and VPNs,
 * each with its count and how many answered their last check. A "Check all"
 * run shows its progress on the row it belongs to. A row pushes its list on
 * the stack of the tab in front.
 */
export function RoutesEntry() {
  const { t } = useTranslation();
  const { push } = useShell();
  const egress = useEgress();
  const library = egress.library;

  const describe = (routes: readonly RouteEntry[], kind: "proxy" | "vpn") => {
    if (!library) {
      return egress.error ? t("routes.list.unread") : t("routes.list.reading");
    }
    const run = runOver(egress, routes);
    if (run) {
      return t("routes.list.runProgress", { done: run.done, total: run.total });
    }
    if (routes.length === 0) return t(`routes.entry.${kind}.none`);
    return t("routes.entry.saved", {
      ok: routes.filter((route) => route.lastCheck?.ok).length,
    });
  };

  const proxies = library?.proxies ?? [];
  const vpns = library?.vpns ?? [];

  return (
    <Group title={t("routes.entry.title")} footer={t("routes.entry.footer")}>
      <Row
        icon={<ProxyGlyph className="size-5" />}
        label={t("routes.list.proxy.title")}
        description={describe(proxies, "proxy")}
        detail={library ? String(proxies.length) : undefined}
        onPress={() => push(ROUTES.proxies)}
      />
      <Row
        icon={<VpnGlyph className="size-5" />}
        label={t("routes.list.vpn.title")}
        description={describe(vpns, "vpn")}
        detail={library ? String(vpns.length) : undefined}
        onPress={() => push(ROUTES.vpns)}
      />
    </Group>
  );
}
