"use client";

import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import {
  groupByLevel,
  groupByVersion,
  recommendedImage,
  tagLabel,
  tagNote,
  versionName,
} from "@/components/images/catalogue-model";
import { ImageAction, imageLine } from "@/components/images/image-action";
import { useCatalogue, useHostAbi } from "@/components/images/library-store";
import {
  imageDrawing,
  PackageDrawing,
} from "@/components/images/package-drawing";
import { LIBRARY } from "@/components/images/view-state";
import { Group, Row, Screen, Switch } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import { useDownloads } from "@/hooks/download-store";
import { formatBytes } from "@/lib/format";
import type { SystemImage } from "@/types/sdk";

/**
 * One Android version. The recommended image comes first with its one action;
 * every other variant on this computer's ABI follows, grouped by API level,
 * and the other ABIs are one switch away.
 */
export function VersionScreen({ versionKey }: { versionKey: string }) {
  const { t } = useTranslation();
  const { sdk, push } = useShell();
  const sdkPath = sdk?.ready ? sdk.sdk_path : null;
  const catalogue = useCatalogue(sdkPath);
  const hostAbi = useHostAbi();
  const { byPackage } = useDownloads();
  const [everyAbi, setEveryAbi] = useState(false);

  const group = useMemo(
    () =>
      groupByVersion(catalogue.images).find((each) => each.key === versionKey),
    [catalogue.images, versionKey],
  );
  const pick = group ? recommendedImage(group.images, hostAbi) : null;
  const others = (group?.images ?? []).filter(
    (image) =>
      image !== pick && (everyAbi || !hostAbi || image.abi === hostAbi),
  );
  const levels = groupByLevel(others);
  const hiddenAbis = hostAbi
    ? (group?.images ?? []).filter((image) => image.abi !== hostAbi).length
    : 0;
  const open = (image: SystemImage) =>
    push(LIBRARY.image, { package: image.package });

  const title = group
    ? versionName(group)
    : versionName({ key: versionKey, major: Number(versionKey) || null });

  if (!group) {
    return (
      <Screen title={title}>
        <Group>
          <Row
            label={
              catalogue.state === "loading"
                ? t("library.home.reading")
                : t("library.version.gone")
            }
          />
        </Group>
      </Screen>
    );
  }

  return (
    <Screen
      title={title}
      subtitle={t("library.version.subtitle", {
        count: group.images.length,
        installed: group.installed,
      })}
    >
      {pick ? (
        <Group
          title={t("library.version.recommended")}
          footer={t("library.version.recommendedNote", { abi: pick.abi })}
        >
          <button
            type="button"
            data-pressable
            onClick={() => open(pick)}
            className="group-row flex w-full items-center gap-4 px-4 pt-4 pb-3 text-left"
          >
            <PackageDrawing
              {...imageDrawing(pick, byPackage[pick.package])}
              size={64}
            />
            <span className="min-w-0 flex-1">
              <span className="text-ink block text-lg leading-6 font-semibold">
                {tagLabel(pick.tag, t)}
              </span>
              <span className="text-muted mt-0.5 block text-sm">
                {tagNote(pick.tag, t)}
              </span>
              <span className="font-data text-muted mt-1 block text-xs">
                {imageLine(pick)}
              </span>
            </span>
          </button>
          <div className="px-4 pb-4">
            <ImageAction image={pick} sdkPath={sdkPath} />
          </div>
        </Group>
      ) : null}

      {levels.map((level) => (
        <Group
          key={level.label}
          title={
            level.preview
              ? t("library.version.levelPreview", { level: level.label })
              : t("library.version.level", { level: level.label })
          }
        >
          {level.images.map((image) => (
            <VariantRow
              key={image.package}
              image={image}
              hostAbi={hostAbi}
              onOpen={() => open(image)}
              drawing={imageDrawing(image, byPackage[image.package])}
            />
          ))}
        </Group>
      ))}

      {hostAbi && hiddenAbis > 0 ? (
        <Group footer={t("library.version.everyAbiNote", { abi: hostAbi })}>
          <Row
            label={t("library.version.everyAbi")}
            description={t("library.version.everyAbiCount", {
              count: hiddenAbis,
            })}
          >
            <Switch
              checked={everyAbi}
              onChange={setEveryAbi}
              label={t("library.version.everyAbi")}
            />
          </Row>
        </Group>
      ) : null}
    </Screen>
  );
}

function VariantRow({
  image,
  hostAbi,
  drawing,
  onOpen,
}: {
  image: SystemImage;
  hostAbi: string | null;
  drawing: ReturnType<typeof imageDrawing>;
  onOpen: () => void;
}) {
  const { t } = useTranslation();
  const note = !image.installable_here
    ? t("library.image.unsupported")
    : image.update_available
      ? t("library.image.updateAvailable")
      : image.installed
        ? t("library.image.installed")
        : hostAbi && image.abi !== hostAbi
          ? t("library.image.foreignAbi")
          : null;
  return (
    <Row
      icon={<PackageDrawing {...drawing} size={28} />}
      label={tagLabel(image.tag, t)}
      description={[image.abi, note].filter(Boolean).join(" · ")}
      detail={image.size_bytes === null ? null : formatBytes(image.size_bytes)}
      onPress={onOpen}
    />
  );
}
