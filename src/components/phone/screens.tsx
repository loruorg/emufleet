"use client";

import { useTranslation } from "react-i18next";

import { DeviceScreen, SectionScreen } from "@/components/phone/device-screen";
import { FleetHome } from "@/components/phone/fleet-home";
import { Screen } from "@/components/phone/screen";
import { panes, screens } from "@/components/shell/shell-context";

/**
 * The phone frame's own registrations: the fleet tab's root, and the screens
 * any surface can push by id. A surface can replace any of them by
 * registering the same id.
 */
export function usePhoneScreens() {
  const { t } = useTranslation();

  panes.useRegister(
    [
      {
        id: "fleet",
        order: 10,
        icon: "fleet",
        label: t("phone.tabs.fleet"),
        screen: true,
        render: () => <FleetHome />,
      },
    ],
    [t],
  );

  screens.useRegister(
    [
      {
        id: "device",
        title: () => t("phone.device.title"),
        render: (params) => <DeviceScreen id={params.id ?? ""} />,
      },
      {
        id: "section",
        title: () => t("phone.device.title"),
        render: (params) => (
          <SectionScreen
            deviceId={params.device ?? ""}
            sectionId={params.section ?? ""}
          />
        ),
      },
      {
        id: "pane",
        title: (params) => params.pane ?? "",
        render: (params) => <PaneScreen id={params.pane ?? ""} />,
      },
    ],
    [t],
  );
}

/** A registered pane that is not a tab, pushed as a screen of its own. */
function PaneScreen({ id }: { id: string }) {
  const { t } = useTranslation();
  const entry = panes.useEntries().find((candidate) => candidate.id === id);
  if (!entry) {
    return (
      <Screen title={t("phone.missingScreen")} compact>
        <span />
      </Screen>
    );
  }
  if (entry.screen) return <>{entry.render()}</>;
  return <Screen title={entry.label}>{entry.render()}</Screen>;
}
