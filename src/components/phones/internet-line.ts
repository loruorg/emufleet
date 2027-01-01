"use client";

import { useTranslation } from "react-i18next";

import { findRoute, useEgress } from "@/components/routes/store";
import type { Phone } from "@/types/phones";

/** How the phone is connected, in a few words. */
export function useInternetLine(phone: Phone): string {
  const { t } = useTranslation();
  const { library } = useEgress();
  const { network, sim } = phone.device;
  if (network.kind === "none" || network.is_airplane) return t("phones.off");
  const { route } = phone;
  if (route.kind === "route") {
    return (
      findRoute(library, route.routeId)?.name ?? t("phones.internet.goneRoute")
    );
  }
  return network.kind === "mobile"
    ? sim.operator_name || t("phones.internet.mobile")
    : t(`phones.internet.${network.kind}`);
}
