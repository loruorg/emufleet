"use client";

import { useTranslation } from "react-i18next";

import { AddArea } from "@/components/compat/add-area";
import { PhonesMark } from "@/components/icons";
import { Group, Row, Screen } from "@/components/phone/screen";
import { PHONE_SCREENS } from "@/components/phones/screens";
import { useShell } from "@/components/shell/shell-context";

/** The Add tab: an app, which most people want, or a phone. */
export function AddHome() {
  const { t } = useTranslation();
  const { setPane, show } = useShell();
  return (
    <Screen title={t("compat.add.pane")}>
      <div className="px-4 pb-8">
        <AddArea onAdd={() => setPane("apps")} />
      </div>
      <Group>
        <Row
          icon={<PhonesMark className="size-5" />}
          label={t("phones.new.action")}
          description={t("compat.add.phoneBody")}
          onPress={() => show("phones", PHONE_SCREENS.new)}
        />
      </Group>
    </Screen>
  );
}
