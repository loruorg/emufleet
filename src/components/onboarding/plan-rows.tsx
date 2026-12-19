"use client";

import { useTranslation } from "react-i18next";

import { Check } from "@/components/icons";
import { Row } from "@/components/phone/screen";
import { packageDone, type RunView } from "@/components/phone/setup-model";
import { StatusDot } from "@/components/phone/status-dot";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { InstallJob } from "@/hooks/download-store";
import { androidName } from "@/lib/android";
import { formatBytes } from "@/lib/format";
import type { ImageChoice, PlannedPackage } from "@/types/setup";

type Jobs = Readonly<Record<string, InstallJob | undefined>>;
type Mark = "waiting" | "active" | "done" | "failed";

/**
 * What setup downloads, one row per package, then the first device. Before
 * the run a row gives the size; during it, the bytes of that package. The
 * image row picks the Android version until the run starts.
 */
export function PlanRows({
  packages,
  run,
  jobs,
  running,
  images,
  chosen,
  onChoose,
  deviceMark,
  failedPackage,
}: {
  packages: readonly PlannedPackage[];
  run: RunView;
  jobs: Jobs;
  running: boolean;
  images: readonly ImageChoice[];
  chosen: ImageChoice | null;
  onChoose: (pkg: string) => void;
  deviceMark: Mark;
  failedPackage: string | null;
}) {
  const { t } = useTranslation();

  const markOf = (pkg: PlannedPackage): Mark => {
    if (pkg.path === failedPackage) return "failed";
    if (packageDone(run, jobs, pkg.path)) return "done";
    const job = jobs[pkg.path];
    if (running && job && !job.terminal && job.phase !== "queued")
      return "active";
    return "waiting";
  };

  const detailOf = (pkg: PlannedPackage, mark: Mark): string => {
    const job = jobs[pkg.path];
    if (mark === "active" && job) {
      if (job.phase === "extract") return t("onboarding.stage.unpacking");
      return t("onboarding.bytes", {
        done: formatBytes(Math.min(pkg.size, job.bytes ?? 0)),
        total: formatBytes(pkg.size),
      });
    }
    return formatBytes(pkg.size);
  };

  const labelOf = (pkg: PlannedPackage): string =>
    pkg.role === "system_image"
      ? androidName(chosen ? chosen.api_level : levelFromPath(pkg.path))
      : t(`onboarding.package.${pkg.role}`);

  return (
    <div className="inset-group">
      {packages.map((pkg) => {
        const mark = markOf(pkg);
        const picker =
          !running && pkg.role === "system_image" && images.length > 1;
        return (
          <Row
            key={pkg.path}
            icon={<PlanMark mark={mark} fraction={fractionOf(pkg, jobs)} />}
            label={labelOf(pkg)}
            detail={picker ? null : detailOf(pkg, mark)}
            numeric
          >
            {picker ? (
              <Select value={chosen?.package ?? ""} onValueChange={onChoose}>
                <SelectTrigger
                  size="sm"
                  aria-label={t("setup.versionLabel")}
                  className="w-auto"
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {images.map((choice) => (
                    <SelectItem key={choice.package} value={choice.package}>
                      {androidName(choice.api_level)}
                      {" · "}
                      {formatBytes(choice.size)}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            ) : null}
          </Row>
        );
      })}
      <Row
        icon={<PlanMark mark={deviceMark} fraction={0.3} />}
        label={t("onboarding.device")}
        detail={t("onboarding.deviceDetail")}
        numeric={false}
      />
    </div>
  );
}

function fractionOf(pkg: PlannedPackage, jobs: Jobs): number {
  const job = jobs[pkg.path];
  if (!job || pkg.size === 0) return 0.08;
  return Math.max(0.08, Math.min(1, (job.bytes ?? 0) / pkg.size));
}

function levelFromPath(path: string): string {
  return /android-([^;]+)/.exec(path)?.[1] ?? "";
}

/** Done is a still check; the part at work fills its ring. */
export function PlanMark({ mark, fraction }: { mark: Mark; fraction: number }) {
  if (mark === "done")
    return <Check className="plan-done size-4" aria-hidden="true" />;
  return (
    <span className="text-ink">
      <StatusDot
        status={
          mark === "active"
            ? "booting"
            : mark === "failed"
              ? "error"
              : "stopped"
        }
        progress={fraction}
      />
    </span>
  );
}
