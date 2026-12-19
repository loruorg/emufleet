"use client";

import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import { useTranslation } from "react-i18next";

import { Copy, Trash } from "@/components/icons";
import {
  tagLabel,
  tagNote,
  versionKey,
  versionName,
} from "@/components/images/catalogue-model";
import { packageTitle } from "@/components/images/download-row";
import { ImageAction } from "@/components/images/image-action";
import {
  reloadImages,
  useCatalogue,
  useHostAbi,
} from "@/components/images/library-store";
import {
  imageDrawing,
  PackageDrawing,
} from "@/components/images/package-drawing";
import {
  Group,
  Pill,
  RoundButton,
  Row,
  Screen,
} from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import { useDownloads } from "@/hooks/download-store";
import { useImageDependents } from "@/hooks/use-images";
import { formatBytes, NO_VALUE } from "@/lib/format";
import { showSuccessToast } from "@/lib/toast-utils";
import { revisionLabel, type SystemImage } from "@/types/sdk";

/**
 * One system image: the package drawn large, its one action, its facts, and
 * removal behind an inline check of which devices it would break.
 */
export function ImageScreen({ pkg }: { pkg: string }) {
  const { t } = useTranslation();
  const { sdk } = useShell();
  const sdkPath = sdk?.ready ? sdk.sdk_path : null;
  const catalogue = useCatalogue(sdkPath);
  const hostAbi = useHostAbi();
  const { byPackage } = useDownloads();
  const image = catalogue.images.find((each) => each.package === pkg) ?? null;
  const job = byPackage[pkg];

  if (!image) {
    return (
      <Screen title={packageTitle(pkg, t)}>
        <Group footer={<span className="font-data break-all">{pkg}</span>}>
          <Row
            label={
              catalogue.state === "loading"
                ? t("library.home.reading")
                : t("library.image.gone")
            }
          />
        </Group>
      </Screen>
    );
  }

  const version = versionName({
    key: versionKey(image),
    major: image.api_major,
  });
  const busy = Boolean(job && !job.terminal);

  return (
    <Screen
      title={tagLabel(image.tag, t)}
      subtitle={`${version} · API ${image.api_level} · ${image.abi}`}
    >
      <div className="flex flex-col items-center px-5 pt-2 pb-6">
        <PackageDrawing
          {...imageDrawing(image, job)}
          size={136}
          ground="var(--ground)"
        />
        <p className="font-data text-muted mt-3 text-xs">
          {image.size_bytes === null
            ? NO_VALUE
            : t(
                image.installed
                  ? "library.image.onDisk"
                  : "library.image.downloadSize",
                { size: formatBytes(image.size_bytes) },
              )}
        </p>
      </div>

      <div className="px-5 pb-6">
        <ImageAction image={image} sdkPath={sdkPath} />
        {tagNote(image.tag, t) ? (
          <p className="text-muted mt-3 text-xs leading-relaxed">
            {tagNote(image.tag, t)}
          </p>
        ) : null}
        {image.preview ? (
          <p className="text-muted mt-2 text-xs leading-relaxed">
            {t("library.image.previewNote")}
          </p>
        ) : null}
        {hostAbi && image.abi !== hostAbi ? (
          <p className="text-muted mt-2 text-xs leading-relaxed">
            {t("library.image.foreignAbiNote", { abi: hostAbi })}
          </p>
        ) : null}
      </div>

      <Facts image={image} version={version} />

      {image.installed && !busy && sdkPath ? (
        <Removal image={image} sdkPath={sdkPath} />
      ) : null}
    </Screen>
  );
}

function Facts({ image, version }: { image: SystemImage; version: string }) {
  const { t } = useTranslation();
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(image.package);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1600);
    } catch {
      setCopied(false);
    }
  };

  return (
    <Group title={t("library.image.facts")}>
      <Row label={t("library.image.version")} detail={version} />
      <Row label={t("library.image.level")} detail={String(image.api_level)} />
      <Row label={t("library.image.variant")} detail={image.tag} />
      <Row label={t("library.image.abi")} detail={image.abi} />
      {image.installed_revision ? (
        <Row
          label={t("library.image.installedRevision")}
          detail={revisionLabel(image.installed_revision)}
        />
      ) : null}
      {image.available_revision ? (
        <Row
          label={t("library.image.availableRevision")}
          detail={revisionLabel(image.available_revision)}
        />
      ) : null}
      <Row
        label={t("library.image.package")}
        description={
          <span className="font-data break-all">{image.package}</span>
        }
      >
        <RoundButton
          label={copied ? t("library.image.copied") : t("library.image.copy")}
          onClick={() => void copy()}
          className="-mr-2"
        >
          <Copy className="size-4" />
        </RoundButton>
      </Row>
    </Group>
  );
}

/**
 * Removing an image deletes gigabytes and stops every device built on it from
 * starting, so the devices at risk are named before the remove control is
 * offered, and the control says what it will break.
 */
function Removal({ image, sdkPath }: { image: SystemImage; sdkPath: string }) {
  const { t } = useTranslation();
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const check = useImageDependents(asking ? image.package : null);
  const blocked = check.dependents.length > 0;
  const name = packageTitle(image.package, t);

  const remove = async () => {
    setBusy(true);
    setFailure(null);
    try {
      await invoke(
        blocked
          ? "force_uninstall_system_image_cmd"
          : "uninstall_system_image_cmd",
        { sdkPath, package: image.package },
      );
      showSuccessToast(t("library.remove.done", { name }));
      setAsking(false);
      await reloadImages();
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(false);
    }
  };

  if (!asking) {
    return (
      <Group>
        <Row
          icon={<Trash className="size-5" />}
          label={t("library.remove.open")}
          description={
            image.size_bytes === null
              ? undefined
              : t("library.remove.frees", {
                  size: formatBytes(image.size_bytes),
                })
          }
          onPress={() => setAsking(true)}
          chevron={false}
        />
      </Group>
    );
  }

  return (
    <Group title={t("library.remove.title")}>
      <div className="group-row px-4 py-3.5" aria-live="polite">
        {check.state === "loading" ? (
          <p className="text-muted text-sm">{t("library.remove.checking")}</p>
        ) : check.state === "error" ? (
          <>
            <p className="text-ink text-sm">
              {t("library.remove.checkFailed")}
            </p>
            <p className="font-data text-muted mt-1 text-xs break-words">
              {check.error}
            </p>
          </>
        ) : blocked ? (
          <>
            <p className="text-ink text-sm text-pretty">
              {t("library.remove.dependents", {
                count: check.dependents.length,
              })}
            </p>
            <ul className="mt-2 flex flex-col gap-1">
              {check.dependents.map((device) => (
                <li key={device.device_id} className="text-sm">
                  <span className="text-ink">{device.display_name}</span>
                  <span className="font-data text-muted ml-2 text-xs">
                    {device.avd_name}
                  </span>
                </li>
              ))}
            </ul>
          </>
        ) : (
          <p className="text-muted text-sm text-pretty">
            {t("library.remove.safe")}
          </p>
        )}

        {failure ? (
          <div className="mt-3">
            <p className="text-ink text-sm">{t("library.remove.failed")}</p>
            <p className="font-data text-muted mt-1 text-xs break-words">
              {failure}
            </p>
          </div>
        ) : null}

        <div className="mt-4 flex flex-wrap gap-2">
          <Pill
            tone="solid"
            onClick={() => void remove()}
            disabled={busy || check.state === "loading"}
            aria-busy={busy}
          >
            <Trash className="size-4" />
            {busy
              ? t("library.remove.working")
              : blocked
                ? t("library.remove.force", { count: check.dependents.length })
                : t("library.remove.confirm")}
          </Pill>
          <Pill
            tone="ghost"
            onClick={() => {
              setAsking(false);
              setFailure(null);
            }}
            disabled={busy}
          >
            {t("library.remove.keep")}
          </Pill>
        </div>
      </div>
    </Group>
  );
}
