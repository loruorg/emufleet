"use client";

import { useTranslation } from "react-i18next";

import { AddArea } from "@/components/compat/add-area";
import { STEP_SCREEN } from "@/components/create/flow";
import { Fleet } from "@/components/icons";
import { openSetup } from "@/components/onboarding/store";
import { Group, Row, Screen } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";

/** The Add tab: an app, which most people want, or a new emulator. */
export function AddHome() {
  const { t } = useTranslation();
  const { push, setPane, sdk } = useShell();
  return (
    <Screen title={t("compat.add.pane")}>
      <div className="px-4 pb-8">
        <AddArea onAdd={() => setPane("apps")} />
      </div>
      <Group>
        <Row
          icon={<Fleet className="size-5" />}
          label={t("compat.add.emulator")}
          description={t("compat.add.emulatorBody")}
          // Without the tools the wizard could not make one, and setup does.
          onPress={() =>
            sdk?.ready ? push(STEP_SCREEN.form) : openSetup({ for: "emulator" })
          }
        />
      </Group>
    </Screen>
  );
}
