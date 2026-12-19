"use client";

/**
 * What an APK is, and what it did on every device.
 *
 * Two components: the Apps section shows the APK, and the install sheet shows
 * the run, so a dragged install and a typed one report identically.
 */

import type { TFunction } from "i18next";
import { useMemo } from "react";

import { Verdict } from "@/components/inspector/apps/parts";
import { Fact, Meter, Rows } from "@/components/inspector/kit";
import { Waiting } from "@/components/ui/states";
import { formatBytes } from "@/lib/format";
import { useAnimatedNumber } from "@/lib/motion";
import {
  type ApkInspection,
  abisAreCompatible,
  apkAbis,
  type DeviceInstallOutcome,
  type FleetInstallReport,
  type InstallProgress,
} from "@/types/apps";
import type { Device } from "@/types/device";

/* -------------------------------------------------------------------------
 * The APK
 * ---------------------------------------------------------------------- */

/**
 * What the file says about itself, plus the one check that matters.
 *
 * `INSTALL_FAILED_NO_MATCHING_ABIS` is the most common real failure — an
 * x86_64 build dragged onto an arm64 AVD — and every value needed to predict
 * it is already on screen. So it is predicted here, BEFORE the install, in a
 * sentence that says what to do about it.
 */
export function ApkSummary({
  inspection,
  device,
  t,
}: {
  inspection: ApkInspection;
  device: Device | null;
  t: TFunction;
}) {
  const manifest = inspection.base;
  const abis = manifest ? apkAbis(manifest) : [];
  const compatible = device ? abisAreCompatible(abis, [device.abi]) : true;

  const version =
    manifest?.version_name ??
    (manifest?.version_code !== null && manifest?.version_code !== undefined
      ? String(manifest.version_code)
      : null);

  return (
    <div className="sec-arrive flex flex-col gap-3">
      <p
        className="text-ink truncate text-base font-medium"
        title={inspection.file_name}
      >
        {manifest?.label ?? inspection.file_name}
      </p>

      <Rows>
        {manifest?.package ? (
          <Fact
            label={t("inspectorApps.install.manifest.package")}
            value={manifest.package}
            title={manifest.package}
          />
        ) : null}
        {version ? (
          <Fact
            label={t("inspectorApps.install.manifest.version")}
            value={version}
          />
        ) : null}
        {manifest?.min_sdk ? (
          <Fact
            label={t("inspectorApps.install.manifest.sdk")}
            value={t("inspectorApps.install.manifest.sdkRange", {
              min: manifest.min_sdk,
              target: manifest.target_sdk ?? manifest.min_sdk,
            })}
          />
        ) : null}
        <Fact
          label={t("inspectorApps.install.manifest.abis")}
          title={abis.join(", ")}
          // Struck, not recoloured: in a monochrome ramp a rule through the
          // ABI list is what says "this device cannot run these", and the
          // sentence below names it in full.
          value={
            <span
              style={{
                textDecoration: compatible ? undefined : "line-through",
              }}
            >
              {abis.length === 0
                ? t("inspectorApps.install.manifest.abisNone")
                : abis.join(", ")}
            </span>
          }
        />
        <Fact
          label={t("inspectorApps.install.manifest.size")}
          value={`${formatBytes(inspection.size_bytes)}${
            inspection.parts.length > 1
              ? ` · ${inspection.parts.length} ${t("inspectorApps.install.manifest.parts")}`
              : ""
          }`}
        />
      </Rows>

      {device && !compatible ? (
        <p
          role="alert"
          className="text-ink text-sm font-medium text-pretty"
          style={{ color: "var(--error-ink)" }}
        >
          {t("inspectorApps.install.abiClashBody", {
            apk: abis.join(", "),
            device: device.display_name,
            abi: device.abi,
          })}
        </p>
      ) : null}

      {inspection.warnings.map((warning) => (
        <p key={warning} className="text-muted text-xs text-pretty">
          {warning}
        </p>
      ))}
    </div>
  );
}

/* -------------------------------------------------------------------------
 * The run
 * ---------------------------------------------------------------------- */

export interface InstallMonitorProps {
  devices: Device[];
  targets: string[];
  progress: Record<string, InstallProgress>;
  report: FleetInstallReport | null;
  running: boolean;
  error: string | null;
  t: TFunction;
}

/**
 * Device by device, live.
 *
 * While a run is going each row carries its phase and a meter driven by the
 * backend's own `done`/`total`; when it finishes each row becomes its verdict.
 * The rows never reorder, so a device the eye is following stays put.
 */
export function InstallMonitor({
  devices,
  targets,
  progress,
  report,
  running,
  error,
  t,
}: InstallMonitorProps) {
  const byId = useMemo(
    () => new Map(devices.map((device) => [device.id, device])),
    [devices],
  );
  const outcomes = useMemo(() => {
    const map = new Map<string, DeviceInstallOutcome>();
    for (const outcome of report?.results ?? [])
      map.set(outcome.device_id, outcome);
    return map;
  }, [report]);

  const succeeded = useAnimatedNumber(report?.succeeded ?? 0);
  const ids = targets.length > 0 ? targets : [...outcomes.keys()];

  if (ids.length === 0 && !error) return null;

  return (
    <div className="flex flex-col gap-3">
      {error ? (
        <Verdict
          ok={false}
          title={error}
          detailsLabel={t("inspectorApps.state.details")}
          hideLabel={t("inspectorApps.state.hideDetails")}
        />
      ) : null}

      {report ? (
        <p
          className="text-ink text-sm"
          style={{ fontWeight: report.failed === 0 ? 400 : 500 }}
        >
          {report.failed === report.total && report.total > 0
            ? t("inspectorApps.install.failedAll")
            : t("inspectorApps.install.succeeded", {
                count: succeeded,
                total: report.total,
              })}
        </p>
      ) : running ? (
        <Waiting>
          {t("inspectorApps.install.running", { count: ids.length })}
        </Waiting>
      ) : null}

      {(report?.warnings ?? []).map((warning) => (
        <p key={warning} className="text-muted text-xs text-pretty">
          {warning}
        </p>
      ))}

      <ul className="flex flex-col">
        {ids.map((id) => (
          <InstallRow
            key={id}
            name={byId.get(id)?.display_name ?? id}
            phase={progress[id]}
            outcome={outcomes.get(id)}
            running={running}
            t={t}
          />
        ))}
      </ul>
    </div>
  );
}

/** The share of one device's install that is done, or `null` while unknown. */
export function installFraction(
  phase: InstallProgress | undefined,
): number | null {
  if (!phase) return null;
  if (phase.phase === "done" || phase.phase === "failed") return 1;
  return Number.isFinite(phase.total) &&
    phase.total > 0 &&
    Number.isFinite(phase.done)
    ? phase.done / phase.total
    : null;
}

function InstallRow({
  name,
  phase,
  outcome,
  running,
  t,
}: {
  name: string;
  phase: InstallProgress | undefined;
  outcome: DeviceInstallOutcome | undefined;
  running: boolean;
  t: TFunction;
}) {
  const finished = outcome !== undefined;
  const active =
    running && phase?.phase !== "done" && phase?.phase !== "failed";

  return (
    <li className="flex flex-col gap-2 py-3">
      <div className="flex items-baseline gap-3">
        <span className="text-ink min-w-0 flex-1 truncate text-sm" title={name}>
          {name}
        </span>
        {!finished ? (
          <span className="text-muted shrink-0 text-xs">
            {t(`inspectorApps.install.phase.${phase?.phase ?? "resolving"}`)}
          </span>
        ) : null}
      </div>

      {finished ? (
        <Verdict
          ok={outcome.success}
          title={outcome.diagnosis.summary}
          body={outcome.diagnosis.hint}
          raw={outcome.success ? null : outcome.diagnosis.raw}
          detailsLabel={t("inspectorApps.state.details")}
          hideLabel={t("inspectorApps.state.hideDetails")}
        />
      ) : (
        <Meter
          value={
            phase?.phase === "done" ? 1 : active ? installFraction(phase) : 0
          }
          label={name}
        />
      )}
    </li>
  );
}
