"use client";

/**
 * One app, on its own screen.
 *
 * Pushed from a row of the Apps section. The facts come from `dumpsys package`
 * and the verbs sit under them as a list of actions, the way a phone lays out
 * an app's own settings page. A verb that destroys data or turns the app off
 * asks first, under its own row, naming what goes. Runtime permissions follow
 * as switches.
 */

import type { TFunction } from "i18next";
import { useCallback, useState } from "react";
import { useTranslation } from "react-i18next";

import { Icon, type IconName } from "@/components/icons";
import {
  Announce,
  ReadState,
  shortName,
  Verdict,
} from "@/components/inspector/apps/parts";
import { Actions, Fact } from "@/components/inspector/kit";
import { Group, Pill, Row, Screen, Switch } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import { Waiting } from "@/components/ui/states";
import { useDevices } from "@/hooks/use-devices";
import {
  applyLogcatFilter,
  isLive,
  readLogcat,
  startLogcatSession,
} from "@/hooks/use-logcat";
import {
  type PackageVerb,
  runPackageVerb,
  setPackagePermission,
  usePackageDetails,
  type VerbResult,
} from "@/hooks/use-packages";
import { showSuccessToast } from "@/lib/toast-utils";
import { cn } from "@/lib/utils";
import type { RuntimePermission } from "@/types/apps";
import type { Device } from "@/types/device";

export function PackageScreen({
  deviceId,
  packageName,
}: {
  deviceId: string;
  packageName: string;
}) {
  const { t } = useTranslation();
  const devices = useDevices();
  const device = devices.find((entry) => entry.id === deviceId) ?? null;

  if (!device) {
    return (
      <Screen title={t("phone.device.gone")} compact>
        <p className="text-muted px-5 py-6 text-sm">
          {t("phone.device.goneBody")}
        </p>
      </Screen>
    );
  }

  return (
    <Screen
      title={shortName(packageName)}
      subtitle={
        <span className="font-data text-xs break-all">{packageName}</span>
      }
    >
      {device.status === "running" ? (
        <PackageBody device={device} packageName={packageName} t={t} />
      ) : (
        <p className="text-muted px-5 pb-6 text-sm text-pretty">
          {t("inspectorApps.state.needsRunning")}
        </p>
      )}
    </Screen>
  );
}

type ScreenVerb = PackageVerb | "log";

interface VerbEntry {
  verb: ScreenVerb;
  icon: IconName;
  label: string;
  /** The question asked in place, under the row, before the verb runs. */
  confirm?: string;
  destructive?: boolean;
  disabled?: boolean;
}

function PackageBody({
  device,
  packageName,
  t,
}: {
  device: Device;
  packageName: string;
  t: TFunction;
}) {
  const { pop, setPane } = useShell();
  const details = usePackageDetails(device.id, packageName);
  const [busy, setBusy] = useState<ScreenVerb | null>(null);
  const [result, setResult] = useState<VerbResult | null>(null);
  const [confirm, setConfirm] = useState<ScreenVerb | null>(null);
  const [announcement, setAnnouncement] = useState<string | null>(null);

  const showLog = useCallback(async () => {
    // Follow the app's log, also across restarts of its process.
    const filter = { ...readLogcat(device.id).filter, packages: [packageName] };
    setPane("logs");
    if (isLive(readLogcat(device.id).state)) {
      await applyLogcatFilter(device.id, filter);
    } else {
      await startLogcatSession(device.id, { from_now: false, filter });
    }
  }, [device.id, packageName, setPane]);

  const run = useCallback(
    async (verb: ScreenVerb) => {
      setConfirm(null);
      if (verb === "log") {
        void showLog();
        return;
      }
      setBusy(verb);
      setResult(null);
      try {
        const outcome = await runPackageVerb(device.id, verb, packageName);
        setAnnouncement(outcome.message);
        if (verb === "uninstall" && outcome.ok) {
          // The app is gone, so its screen has nothing left to describe.
          showSuccessToast(outcome.message);
          pop();
          return;
        }
        setResult(outcome);
      } catch (error) {
        setResult({
          verb,
          package: packageName,
          ok: false,
          message: String(error),
          raw: null,
        });
        setAnnouncement(String(error));
      } finally {
        setBusy(null);
      }
    },
    [device.id, packageName, pop, showLog],
  );

  const info = details.info;
  const unknown = t("inspectorApps.packages.detail.unknown");
  const system = info?.origin === "system";
  const updated = info?.origin === "updated_system";
  const off = info?.enabled === false;

  const verbs: VerbEntry[] = [
    {
      verb: "launch",
      icon: "play",
      label: t("inspectorApps.packages.open"),
      disabled: (info !== null && !info.launchable) || off,
    },
    { verb: "log", icon: "logcat", label: t("inspectorApps.packages.showLog") },
    {
      verb: "forceStop",
      icon: "stop",
      label: t("inspectorApps.packages.forceStop"),
    },
    {
      verb: "clearData",
      icon: "restart",
      label: t("inspectorApps.packages.clearData"),
      confirm: t("inspectorApps.packages.confirmClear", {
        package: packageName,
      }),
    },
    off
      ? {
          verb: "enable",
          icon: "check",
          label: t("inspectorApps.packages.enable"),
        }
      : {
          verb: "disable",
          icon: "close",
          label: t("inspectorApps.packages.disable"),
          confirm: t("inspectorApps.packages.confirmDisable", {
            package: packageName,
          }),
        },
    {
      verb: "uninstall",
      icon: "trash",
      label: updated
        ? t("inspectorApps.packages.removeUpdates")
        : t("inspectorApps.packages.uninstall"),
      confirm: updated
        ? t("inspectorApps.packages.confirmRemoveUpdates", {
            package: packageName,
            device: device.display_name,
          })
        : t("inspectorApps.packages.confirmUninstall", {
            package: packageName,
            device: device.display_name,
          }),
      destructive: true,
      disabled: system,
    },
  ];

  const footer = [
    info && !info.launchable
      ? t("inspectorApps.packages.detail.noLauncher")
      : null,
    off ? t("inspectorApps.packages.detail.off") : null,
    system ? t("inspectorApps.packages.detail.systemApp") : null,
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <>
      <Announce message={announcement} />

      <Group title={t("inspectorApps.packages.detailsTitle")}>
        {info ? (
          <>
            <Fact
              label={t("inspectorApps.packages.detail.version")}
              value={
                info.version_name ??
                (info.version_code === null
                  ? unknown
                  : String(info.version_code))
              }
            />
            <Fact
              label={t("inspectorApps.packages.detail.installer")}
              value={
                info.installer ?? t("inspectorApps.packages.detail.sideloaded")
              }
            />
            <Fact
              label={t("inspectorApps.packages.detail.abi")}
              value={info.primary_cpu_abi ?? unknown}
            />
            <Fact
              label={t("inspectorApps.packages.detail.sdk")}
              value={
                info.target_sdk === null ? unknown : String(info.target_sdk)
              }
            />
            <Fact
              label={t("inspectorApps.packages.detail.installed")}
              value={info.first_install_time ?? unknown}
              title={info.first_install_time ?? undefined}
            />
            <Fact
              label={t("inspectorApps.packages.detail.updated")}
              value={info.last_update_time ?? unknown}
              title={info.last_update_time ?? undefined}
            />
            <Fact
              label={t("inspectorApps.packages.detail.path")}
              value={info.code_path ?? unknown}
              title={info.code_path ?? undefined}
              copy={info.code_path ?? undefined}
            />
          </>
        ) : (
          <div className="px-4 py-3.5">
            <ReadState
              state={details.state}
              error={details.error}
              retryLabel={t("inspectorApps.state.retry")}
              loadingLabel={t("inspectorApps.state.loading", {
                what: t("inspectorApps.packages.detailsWhat"),
              })}
              failedLabel={t("inspectorApps.state.failedTitle", {
                what: t("inspectorApps.packages.detailsWhat"),
              })}
            />
          </div>
        )}
      </Group>

      <Group
        title={t("inspectorApps.packages.actionsTitle")}
        footer={footer || undefined}
      >
        {verbs.map((entry) => (
          <div key={entry.verb}>
            <button
              type="button"
              data-pressable
              data-destructive={entry.destructive ? "" : undefined}
              disabled={busy !== null || entry.disabled}
              aria-expanded={entry.confirm ? confirm === entry.verb : undefined}
              onClick={() =>
                entry.confirm
                  ? setConfirm(confirm === entry.verb ? null : entry.verb)
                  : void run(entry.verb)
              }
              className={cn(
                "group-row flex min-h-12 w-full items-center gap-3 px-4 py-2.5 text-left disabled:opacity-(--disabled)",
                entry.destructive ? "text-ink font-medium" : "text-ink",
              )}
            >
              <Icon name={entry.icon} className="size-5 shrink-0" />
              <span className="min-w-0 flex-1 text-base">{entry.label}</span>
              {busy === entry.verb ? (
                <span className="text-muted shrink-0 text-xs">
                  {t("inspectorApps.packages.working")}
                </span>
              ) : null}
            </button>
            {confirm === entry.verb && entry.confirm ? (
              // Under the row that asked, so the question is where the eye is.
              <div className="flex flex-col gap-3 px-4 pt-1 pb-4" role="alert">
                <p className="text-ink text-sm font-medium text-pretty">
                  {entry.confirm}
                </p>
                <Actions fill>
                  <Pill
                    size="md"
                    className="h-11"
                    onClick={() => setConfirm(null)}
                  >
                    {t("inspectorApps.packages.confirmNo")}
                  </Pill>
                  <Pill
                    tone="ghost"
                    size="md"
                    data-destructive=""
                    className="h-11"
                    onClick={() => void run(entry.verb)}
                  >
                    {t("inspectorApps.packages.confirmYes")}
                  </Pill>
                </Actions>
              </div>
            ) : null}
          </div>
        ))}
      </Group>

      {info && info.permissions.length > 0 ? (
        <PermissionGroup
          deviceId={device.id}
          packageName={packageName}
          permissions={info.permissions}
          onResult={(outcome) => {
            setResult(outcome);
            setAnnouncement(outcome.message);
          }}
          t={t}
        />
      ) : null}

      {busy ? (
        <div className="px-5 pb-6">
          <Waiting>{t("inspectorApps.packages.working")}</Waiting>
        </div>
      ) : null}

      {result ? (
        <div className="px-5 pb-6">
          <Verdict
            ok={result.ok}
            title={result.message}
            raw={result.ok ? null : result.raw}
            detailsLabel={t("inspectorApps.state.details")}
            hideLabel={t("inspectorApps.state.hideDetails")}
          />
        </div>
      ) : null}
    </>
  );
}

/** Runtime permissions as switches. A fixed one cannot change and says so. */
function PermissionGroup({
  deviceId,
  packageName,
  permissions,
  onResult,
  t,
}: {
  deviceId: string;
  packageName: string;
  permissions: RuntimePermission[];
  onResult: (outcome: VerbResult) => void;
  t: TFunction;
}) {
  const [pending, setPending] = useState<string | null>(null);

  const toggle = async (permission: RuntimePermission, granted: boolean) => {
    setPending(permission.name);
    try {
      const outcome = await setPackagePermission(
        deviceId,
        packageName,
        permission.name,
        granted,
      );
      onResult({
        verb: granted ? "enable" : "disable",
        package: packageName,
        ok: outcome.succeeded,
        message: outcome.message,
        raw: outcome.raw,
      });
    } catch (error) {
      onResult({
        verb: granted ? "enable" : "disable",
        package: packageName,
        ok: false,
        message: String(error),
        raw: null,
      });
    } finally {
      setPending(null);
    }
  };

  return (
    <Group
      title={t("inspectorApps.packages.permissionsTitle")}
      footer={t("inspectorApps.packages.permissionsHint")}
    >
      {permissions.map((permission) => {
        const short = permission.name.split(".").pop() ?? permission.name;
        return (
          <Row
            key={permission.name}
            label={<span className="font-data text-sm">{short}</span>}
            description={
              permission.fixed
                ? t("inspectorApps.packages.permissionFixed")
                : undefined
            }
          >
            <Switch
              checked={permission.granted}
              label={permission.name}
              disabled={permission.fixed || pending !== null}
              onChange={(next) => void toggle(permission, next)}
            />
          </Row>
        );
      })}
    </Group>
  );
}
