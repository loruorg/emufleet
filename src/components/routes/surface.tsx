"use client";

import { useTranslation } from "react-i18next";

import { commands } from "@/components/command-palette/registry";
import { requestConnectScreen } from "@/components/connect/requests";

import { ProxyScreen, VpnScreen } from "@/components/routes/detail-screens";
import {
  DeviceRouteCard,
  RoutePickerScreen,
  RouteSummary,
} from "@/components/routes/device-route";
import { ExportScreen } from "@/components/routes/export-screen";
import { ImportScreen } from "@/components/routes/import-screen";
import { RouteListScreen } from "@/components/routes/list-screen";
import { ROUTES } from "@/components/routes/model";
import { ProxyFormScreen } from "@/components/routes/proxy-form";
import { checkAll, useEgress } from "@/components/routes/store";
import {
  inspectorSections,
  SECTION_BAND,
  screens,
} from "@/components/shell/shell-context";

/** The device screen row id of a device's route. */
const ROUTE_SECTION = "routes.route";

const kindOf = (value: string | undefined): "proxy" | "vpn" =>
  value === "vpn" ? "vpn" : "proxy";

/**
 * Everything the routes interface adds to the shell: the screens any tab
 * can push (the routes group on Connect and Settings opens the lists; a
 * device opens the picker), and a Route row on every device screen, beside
 * the network.
 */
export function RoutesSurface() {
  const { t } = useTranslation();
  const egress = useEgress();
  const routeIds = [
    ...(egress.library?.proxies ?? []),
    ...(egress.library?.vpns ?? []),
  ].map((route) => route.id);

  commands.useRegister(
    [
      {
        id: "routes.proxies",
        group: "system",
        icon: "connect",
        title: t("routes.commands.proxies"),
        keywords: t("routes.commands.keywords").split(" "),
        run: (ctx) => {
          requestConnectScreen(ROUTES.proxies);
          ctx.setPane("connect");
          ctx.close();
        },
      },
      {
        id: "routes.vpns",
        group: "system",
        icon: "connect",
        title: t("routes.commands.vpns"),
        keywords: t("routes.commands.keywords").split(" "),
        run: (ctx) => {
          requestConnectScreen(ROUTES.vpns);
          ctx.setPane("connect");
          ctx.close();
        },
      },
      {
        id: "routes.checkAll",
        group: "system",
        icon: "connect",
        title: t("routes.commands.checkAll"),
        keywords: t("routes.commands.keywords").split(" "),
        hint: () => String(routeIds.length),
        enabled: () => routeIds.length > 0 && !egress.run,
        run: (ctx) => {
          ctx.close();
          void checkAll(routeIds);
        },
      },
    ],
    [t, routeIds.join(","), egress.run],
  );

  screens.useRegister(
    [
      {
        id: ROUTES.proxies,
        title: () => t("routes.list.proxy.title"),
        render: () => <RouteListScreen kind="proxy" />,
      },
      {
        id: ROUTES.vpns,
        title: () => t("routes.list.vpn.title"),
        render: () => <RouteListScreen kind="vpn" />,
      },
      {
        id: ROUTES.proxy,
        title: () => t("routes.detail.proxy"),
        render: (params) => <ProxyScreen id={params.id ?? ""} />,
      },
      {
        id: ROUTES.vpn,
        title: () => t("routes.detail.vpn"),
        render: (params) => <VpnScreen id={params.id ?? ""} />,
      },
      {
        id: ROUTES.add,
        title: () => t("routes.form.title"),
        render: (params) => (
          <ProxyFormScreen id={params.id} back={params.back === "1"} />
        ),
      },
      {
        id: ROUTES.import,
        title: (params) => t(`routes.import.${kindOf(params.kind)}.title`),
        render: (params) => <ImportScreen kind={kindOf(params.kind)} />,
      },
      {
        id: ROUTES.export,
        title: (params) => t(`routes.export.${kindOf(params.kind)}.title`),
        render: (params) => (
          <ExportScreen
            kind={kindOf(params.kind)}
            ids={(params.ids ?? "").split(",").filter(Boolean)}
          />
        ),
      },
      {
        id: ROUTES.pick,
        title: () => t("routes.pick.title"),
        render: (params) => (
          <RoutePickerScreen deviceId={params.device ?? ""} />
        ),
      },
    ],
    [t],
  );

  inspectorSections.useRegister(
    [
      {
        id: ROUTE_SECTION,
        // Right after the device's own network, before the radio.
        order: SECTION_BAND.state + 1.5,
        title: t("routes.device.title"),
        summary: (device) => <RouteSummary device={device} />,
        render: (device) => (
          <DeviceRouteCard device={device} labelled={false} />
        ),
      },
    ],
    [t],
  );

  return null;
}
