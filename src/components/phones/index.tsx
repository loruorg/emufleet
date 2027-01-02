"use client";

import { useTranslation } from "react-i18next";

import { commands } from "@/components/command-palette/registry";
import { BatteryScreen } from "@/components/phones/battery-screen";
import { CameraScreen } from "@/components/phones/camera-screen";
import {
  ChooseScreen,
  type ChooseWhat,
} from "@/components/phones/choose-screen";
import { phoneCommands } from "@/components/phones/commands";
import { FilesScreen } from "@/components/phones/files-screen";
import { InternetScreen } from "@/components/phones/internet-screen";
import { NewPhone } from "@/components/phones/new-phone";
import { PhoneScreen } from "@/components/phones/phone-screen";
import { PhonesHome } from "@/components/phones/phones-home";
import { PlaceScreen } from "@/components/phones/place-screen";
import {
  RECORD_FIELDS,
  type RecordKind,
} from "@/components/phones/records-model";
import { RecordsScreen } from "@/components/phones/records-screen";
import { RegionScreen } from "@/components/phones/region-screen";
import { PHONE_SCREENS } from "@/components/phones/screens";
import {
  VALUE_GROUPS,
  type ValueGroup,
} from "@/components/phones/values-model";
import { GroupScreen, ValuesScreen } from "@/components/phones/values-screen";
import {
  panes,
  type RouteParams,
  screens,
} from "@/components/shell/shell-context";
import { usePhones } from "@/hooks/use-phones";

const idOf = (params: RouteParams) => params.id ?? "";

const recordOf = (kind: string | undefined): RecordKind =>
  kind !== undefined && kind in RECORD_FIELDS
    ? (kind as RecordKind)
    : "contacts";
const groupOf = (group: string | undefined): ValueGroup =>
  group !== undefined && group in VALUE_GROUPS
    ? (group as ValueGroup)
    : "identity";
const CHOICES: readonly ChooseWhat[] = [
  "country",
  "language",
  "zone",
  "operator",
];
const whatOf = (what: string | undefined): ChooseWhat =>
  CHOICES.find((choice) => choice === what) ?? "country";

/** What phones contribute to the shell: a tab, its screens and commands. */
export function PhonesSurface() {
  const { t } = useTranslation();
  const phones = usePhones();

  panes.useRegister(
    [
      {
        id: "phones",
        order: 10,
        render: () => <PhonesHome />,
      },
    ],
    [],
  );

  screens.useRegister(
    [
      {
        id: PHONE_SCREENS.new,
        title: () => t("phones.new.title"),
        render: () => <NewPhone />,
      },
      {
        id: PHONE_SCREENS.phone,
        title: () => t("phones.title"),
        render: (params) => <PhoneScreen id={idOf(params)} />,
      },
      {
        id: PHONE_SCREENS.place,
        title: () => t("phones.place.title"),
        render: (params) => <PlaceScreen id={idOf(params)} />,
      },
      {
        id: PHONE_SCREENS.battery,
        title: () => t("phones.battery.title"),
        render: (params) => <BatteryScreen id={idOf(params)} />,
      },
      {
        id: PHONE_SCREENS.internet,
        title: () => t("phones.internet.title"),
        render: (params) => <InternetScreen id={idOf(params)} />,
      },
      {
        id: PHONE_SCREENS.region,
        title: () => t("phones.region.title"),
        render: (params) => <RegionScreen id={idOf(params)} />,
      },
      {
        id: PHONE_SCREENS.choose,
        title: (params) => t(`phones.region.${whatOf(params.what)}`),
        render: (params) => (
          <ChooseScreen id={idOf(params)} what={whatOf(params.what)} />
        ),
      },
      {
        id: PHONE_SCREENS.files,
        title: () => t("phones.files.title"),
        render: (params) => <FilesScreen id={idOf(params)} />,
      },
      {
        id: PHONE_SCREENS.camera,
        title: () => t("phones.camera.title"),
        render: (params) => <CameraScreen id={idOf(params)} />,
      },
      {
        id: PHONE_SCREENS.records,
        title: (params) => t(`phones.records.${recordOf(params.kind)}.title`),
        render: (params) => (
          <RecordsScreen id={idOf(params)} kind={recordOf(params.kind)} />
        ),
      },
      {
        id: PHONE_SCREENS.values,
        title: () => t("phones.values.title"),
        render: (params) => <ValuesScreen id={idOf(params)} />,
      },
      {
        id: PHONE_SCREENS.group,
        title: (params) => t(`phones.values.groups.${groupOf(params.group)}`),
        render: (params) => (
          <GroupScreen
            id={idOf(params)}
            group={groupOf(params.group)}
            at={params.at ?? null}
          />
        ),
      },
    ],
    [t],
  );

  commands.useRegister(phoneCommands(t, phones), [t, phones]);

  return null;
}
