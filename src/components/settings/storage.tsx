"use client";

/**
 * Where EmuFleet keeps things on this computer.
 *
 * Every path is read from the backend, never assumed, and each one can be
 * copied and shown in the file manager. EmuFleet owns its data folder
 * outright: the SDK and every device live under it, and nothing is read from
 * or written to `~/.android`.
 */

import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { Group } from "@/components/phone/screen";
import {
  CommitField,
  CopyButton,
  FactRow,
  Note,
  PathText,
  QuietAction,
  RevealButton,
  SettingRow,
} from "@/components/settings/primitives";
import { useShell } from "@/components/shell/shell-context";
import {
  type AppSettings,
  isUsablePath,
  setAppSetting,
  useAppSettings,
} from "@/hooks/use-settings";
import { NO_VALUE } from "@/lib/format";
import type { CaptureSettings } from "@/types/capture";

/** The folder that holds `path`, for either separator. */
function parentOf(path: string): string {
  const trimmed = path.replace(/[\\/]+$/, "");
  const cut = Math.max(trimmed.lastIndexOf("/"), trimmed.lastIndexOf("\\"));
  return cut > 0 ? trimmed.slice(0, cut) : trimmed;
}

function useDevicesDir(): string | null {
  const [dir, setDir] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    invoke<string>("fleet_devices_dir")
      .then((value) => {
        if (live && typeof value === "string") setDir(value);
      })
      .catch(() => {
        if (live) setDir(null);
      });
    return () => {
      live = false;
    };
  }, []);
  return dir;
}

export function StorageGroup() {
  const { t } = useTranslation();
  const { sdk } = useShell();
  const settings = useAppSettings();
  const devicesDir = useDevicesDir();
  const dataDir = devicesDir ? parentOf(devicesDir) : null;
  const sdkPath = sdk?.sdk_path ?? sdk?.managed_path ?? "";

  return (
    <Group
      title={t("settings.groups.storage")}
      footer={t("settings.storage.footer")}
    >
      <FactRow
        stacked
        label={t("settings.storage.data")}
        value={dataDir ? <PathText path={dataDir} /> : NO_VALUE}
        title={dataDir ?? undefined}
      >
        <RevealButton path={dataDir ?? ""} name={t("settings.storage.data")} />
        <CopyButton
          value={dataDir ?? ""}
          label={t("settings.storage.copyData")}
        />
      </FactRow>
      <FactRow
        stacked
        label={t("settings.storage.devices")}
        value={devicesDir ? <PathText path={devicesDir} /> : NO_VALUE}
        title={devicesDir ?? undefined}
      >
        <RevealButton
          path={devicesDir ?? ""}
          name={t("settings.storage.devices")}
        />
        <CopyButton
          value={devicesDir ?? ""}
          label={t("settings.storage.copyDevices")}
        />
      </FactRow>
      <FactRow
        stacked
        label={t("settings.host.sdk")}
        value={
          <>
            <span className="block">
              {sdkPath ? <PathText path={sdkPath} /> : NO_VALUE}
            </span>
            <span className="text-muted mt-1 block font-sans text-xs break-normal">
              {sdk?.sdk_path
                ? t("settings.app.sdkManaged")
                : t("settings.storage.sdkPending")}
            </span>
          </>
        }
        title={sdkPath}
      >
        <RevealButton path={sdkPath} name={t("settings.host.sdk")} />
        <CopyButton value={sdkPath} label={t("settings.storage.copySdk")} />
      </FactRow>
      <CaptureDirControl settings={settings} />
    </Group>
  );
}

/* -------------------------------------------------------------------------
 * Capture directory
 * ---------------------------------------------------------------------- */

function CaptureDirControl({ settings }: { settings: AppSettings }) {
  const { t } = useTranslation();
  const [backend, setBackend] = useState<CaptureSettings | null>(null);
  const [invalid, setInvalid] = useState(false);

  useEffect(() => {
    let live = true;
    invoke<CaptureSettings>("capture_settings")
      .then((value) => {
        if (live) setBackend(value);
      })
      .catch(() => {
        // The field still works: it just cannot show the backend's default.
        if (live) setBackend(null);
      });
    return () => {
      live = false;
    };
  }, []);

  const fallback = backend?.screenshotDir ?? "";
  const effective = settings.captureDir ?? fallback;

  return (
    <SettingRow
      label={t("settings.app.captureDir")}
      value={
        settings.captureDir
          ? t("settings.storage.captureCustom")
          : t("settings.app.captureDirDefault")
      }
      note={
        invalid ? (
          <Note tone="error">{t("settings.app.captureDirInvalid")}</Note>
        ) : (
          <Note>
            <span className="font-data block break-all">
              {effective || NO_VALUE}
            </span>
            {settings.captureDir
              ? t("settings.app.captureExample", {
                  name: backend?.exampleScreenshotName ?? "",
                })
              : null}
          </Note>
        )
      }
    >
      <div className="flex items-center gap-1">
        <div className="min-w-0 flex-1">
          <CommitField
            label={t("settings.app.captureDir")}
            value={settings.captureDir ?? ""}
            placeholder={fallback || t("settings.app.captureDirPlaceholder")}
            action={t("settings.state.apply")}
            invalid={invalid}
            onCommit={(value) => {
              if (value.length === 0) {
                setInvalid(false);
                setAppSetting("captureDir", null);
                return;
              }
              if (!isUsablePath(value)) {
                setInvalid(true);
                return;
              }
              setInvalid(false);
              setAppSetting("captureDir", value);
            }}
          />
        </div>
        <RevealButton path={effective} name={t("settings.app.captureDir")} />
        <CopyButton
          value={effective}
          label={t("settings.storage.copyCaptures")}
        />
      </div>
      <div className="flex flex-wrap gap-1">
        <QuietAction
          className="-ml-3.5"
          onClick={() =>
            void open({
              directory: true,
              multiple: false,
              defaultPath: effective || undefined,
            }).then((picked) => {
              if (typeof picked !== "string") return;
              const usable = isUsablePath(picked);
              setInvalid(!usable);
              if (usable) setAppSetting("captureDir", picked);
            })
          }
        >
          {t("phone.prefs.chooseFolder")}
        </QuietAction>
        {settings.captureDir ? (
          <QuietAction
            onClick={() => {
              setInvalid(false);
              setAppSetting("captureDir", null);
            }}
          >
            {t("settings.app.captureReset")}
          </QuietAction>
        ) : null}
      </div>
    </SettingRow>
  );
}
