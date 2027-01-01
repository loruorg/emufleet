"use client";

import { useTranslation } from "react-i18next";

import { Group } from "@/components/phone/screen";
import { PhoneRow } from "@/components/phones/home-head";
import { PHONE_SCREENS } from "@/components/phones/screens";
import { useShell } from "@/components/shell/shell-context";
import { usePhones } from "@/hooks/use-phones";

/** The phones that go out through a proxy or VPN. Nothing when there is none. */
export function RoutePhones({ routeId }: { routeId: string }) {
  const { t } = useTranslation();
  const { push } = useShell();
  const phones = usePhones().filter(
    ({ route }) => route.kind === "route" && route.routeId === routeId,
  );
  if (phones.length === 0) return null;
  return (
    <Group title={t("phones.internet.usedBy")}>
      {phones.map((phone) => (
        <PhoneRow
          key={phone.id}
          phone={phone}
          onPress={() => push(PHONE_SCREENS.internet, { id: phone.id })}
        />
      ))}
    </Group>
  );
}
