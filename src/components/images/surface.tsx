"use client";

import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";

import { commands } from "@/components/command-palette/registry";
import { ImageScreen } from "@/components/images/image-screen";
import { LibraryHome } from "@/components/images/library-home";
import { reloadImages } from "@/components/images/library-store";
import {
  LicenceScreen,
  LicencesScreen,
} from "@/components/images/licence-screens";
import { SearchScreen } from "@/components/images/search-screen";
import { VersionScreen } from "@/components/images/version-screen";
import { LIBRARY, openInLibrary } from "@/components/images/view-state";
import { Pill } from "@/components/phone/screen";
import {
  inspectorSections,
  panes,
  SECTION_BAND,
  screens,
  useShell,
} from "@/components/shell/shell-context";
import { formatImageLine } from "@/lib/format";
import { invokeList } from "@/lib/ipc";
import type { Device } from "@/types/device";

/** The tab id the tab bar, the palette and `setPane` address the library by. */
const PANE = "images";

/**
 * Everything the library contributes to the shell, registered from one place:
 * the tab root, its pushed screens, the palette commands and the image section
 * of a device. Downloads report themselves in the status bar's own ring.
 */
export function ImagesSurface() {
  const { t } = useTranslation();

  panes.useRegister(
    [
      {
        id: PANE,
        order: 20,
        icon: "image",
        label: t("library.title"),
        screen: true,
        render: () => <LibraryHome />,
      },
    ],
    [t],
  );

  screens.useRegister(
    [
      {
        id: LIBRARY.version,
        title: () => t("library.title"),
        render: (params) => <VersionScreen versionKey={params.key ?? ""} />,
      },
      {
        id: LIBRARY.image,
        title: () => t("library.image.title"),
        render: (params) => <ImageScreen pkg={params.package ?? ""} />,
      },
      {
        id: LIBRARY.search,
        title: () => t("library.search.title"),
        render: (params) => (
          <SearchScreen
            initialFilter={params.filter}
            initialQuery={params.query}
          />
        ),
      },
      {
        id: LIBRARY.licences,
        title: () => t("library.licences.title"),
        render: () => <LicencesScreen />,
      },
      {
        id: LIBRARY.licence,
        title: () => t("library.licence.title"),
        render: (params) => <LicenceScreen id={params.id ?? ""} />,
      },
    ],
    [t],
  );

  commands.useRegister(
    [
      {
        id: "images.open",
        order: 10,
        group: "images",
        icon: "image",
        title: t("library.commands.open"),
        keywords: ["sdk", "system image", "catalogue", "download", "library"],
        run: (ctx) => {
          ctx.setPane(PANE);
          ctx.close();
        },
      },
      {
        id: "images.search",
        order: 15,
        group: "images",
        icon: "search",
        title: t("library.commands.search"),
        keywords: ["find", "filter", "abi", "variant", "api"],
        run: (ctx) => {
          openInLibrary(LIBRARY.search);
          ctx.setPane(PANE);
          ctx.close();
        },
      },
      {
        id: "images.installed",
        order: 20,
        group: "images",
        icon: "image",
        title: t("library.commands.installed"),
        keywords: ["installed", "on disk", "images"],
        run: (ctx) => {
          openInLibrary(LIBRARY.search, { filter: "installed" });
          ctx.setPane(PANE);
          ctx.close();
        },
      },
      {
        id: "images.updates",
        order: 30,
        group: "images",
        icon: "download",
        title: t("library.commands.updates"),
        keywords: ["update", "outdated", "revision"],
        run: (ctx) => {
          openInLibrary(LIBRARY.search, { filter: "updates" });
          ctx.setPane(PANE);
          ctx.close();
        },
      },
      {
        id: "images.reread",
        order: 40,
        group: "images",
        icon: "restart",
        title: t("library.commands.reread"),
        keywords: ["refresh", "reload", "repository", "manifest"],
        run: (ctx) => {
          void reloadImages();
          ctx.setPane(PANE);
          ctx.close();
        },
      },
      {
        id: "images.licences",
        order: 50,
        group: "images",
        icon: "logcat",
        title: t("library.commands.licences"),
        keywords: ["licence", "license", "accept", "gradle", "legal"],
        run: (ctx) => {
          openInLibrary(LIBRARY.licences);
          ctx.setPane(PANE);
          ctx.close();
        },
      },
      {
        id: "images.cancelDownloads",
        order: 60,
        group: "images",
        icon: "close",
        title: t("library.commands.cancelAll"),
        keywords: ["stop", "abort", "download", "install"],
        run: async (ctx) => {
          ctx.close();
          const running = await invokeList<string>(
            "installs_in_flight_cmd",
          ).catch(() => [] as string[]);
          await Promise.all(
            running.map((pkg) =>
              invoke<boolean>("cancel_install_cmd", { package: pkg }).catch(
                () => false,
              ),
            ),
          );
        },
      },
    ],
    [t],
  );

  inspectorSections.useRegister(
    [
      {
        id: "images.systemImage",
        order: SECTION_BAND.identity + 3,
        title: t("library.inspector.title"),
        summary: (device) => (
          <span>{`${device.api_level} · ${device.abi}`}</span>
        ),
        render: (device) => <DeviceImageSection device={device} />,
      },
    ],
    [t],
  );

  return null;
}

/** The package id an AVD's image triple resolves to. */
function packageFor(device: Device): string {
  return `system-images;android-${device.api_level};${device.tag};${device.abi}`;
}

/**
 * Which image backs a device, and the way to it in the library. The device
 * record already carries the triple, so no catalogue read happens here.
 */
function DeviceImageSection({ device }: { device: Device }) {
  const { t } = useTranslation();
  const { setPane } = useShell();
  const pkg = packageFor(device);

  return (
    <div className="flex flex-col gap-3">
      <p className="text-muted text-label">{t("library.inspector.backing")}</p>
      <p className="font-data text-ink text-sm">
        {formatImageLine(device.api_level, device.tag, device.abi)}
      </p>
      <p className="font-data text-muted text-label break-all">{pkg}</p>
      <Pill
        size="sm"
        className="self-start"
        onClick={() => {
          openInLibrary(LIBRARY.image, { package: pkg });
          setPane(PANE);
        }}
      >
        {t("library.inspector.reveal")}
      </Pill>
    </div>
  );
}
