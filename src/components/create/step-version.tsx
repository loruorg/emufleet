"use client";

import type { TFunction } from "i18next";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import {
  ChoiceRow,
  Dock,
  radioKeys,
  StepMeter,
} from "@/components/create/chrome";
import {
  type ImageRow,
  STEP_SCREEN,
  tagLabel,
  tagRank,
  useCreateFlow,
  useStepPresence,
  verdictKey,
} from "@/components/create/flow";
import { Failure, Loading } from "@/components/create/states";
import {
  CATALOGUE_COMMAND,
  IMAGES_COMMAND,
  knownVerdict,
  patchCreation,
  patchDraft,
  verdictsResource,
} from "@/components/create/store";
import { Close, Download } from "@/components/icons";
import {
  reloadCatalogue,
  useCatalogue,
  useLedger,
} from "@/components/images/library-store";
import { licenceNeeded } from "@/components/images/licence-gate";
import { LIBRARY, openInLibrary } from "@/components/images/view-state";
import { openSetup } from "@/components/onboarding/store";
import {
  Group,
  Pill,
  RoundButton,
  Row,
  Screen,
} from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import {
  cancelDownload,
  type InstallJob,
  jobFraction,
  startDownload,
  useDownloads,
} from "@/hooks/download-store";
import { androidName } from "@/lib/android";
import { formatBytes, formatPercent, formatRate } from "@/lib/format";
import type { AbiVerdict } from "@/types/host";
import {
  apiLevelLabel,
  imageKey,
  levelKind,
  type SystemImage,
  suitsHandheld,
} from "@/types/sdk";

/** Newest versions offered for download before "show older" is needed. */
const OFFERS_SHOWN = 4;

/**
 * Step 3: the Android version. Installed images come first, each judged
 * against this host's CPU. A version that is not installed downloads inline,
 * on the same queue as Library, and is picked the moment it lands.
 */
export function VersionStep({ serial }: { serial: string }) {
  const { t } = useTranslation();
  const flow = useCreateFlow();
  const { setPane } = useShell();
  const { live } = useStepPresence(STEP_SCREEN.version, serial);
  const [showAll, setShowAll] = useState(false);
  const { byPackage } = useDownloads();

  const catalogue = useCatalogue(live && flow.sdkReady ? flow.sdkPath : null);
  const ledger = useLedger(live && flow.sdkReady ? flow.sdkPath : null);
  const listing = catalogue.state === "ready" ? catalogue : null;

  const abis = useMemo(
    () =>
      verdictKey([
        ...flow.images.map((row) => row.image.abi),
        ...(listing?.images ?? []).map((image) => image.abi),
      ]),
    [flow.images, listing],
  );
  const verdicts = verdictsResource.useEntry(abis || null, 0).data;

  const offers = useMemo(
    () => bestPerVersion(listing?.images ?? [], verdicts, flow.images),
    [listing, verdicts, flow.images],
  );
  const shown = showAll ? offers : offers.slice(0, OFFERS_SHOWN);

  const runnable = flow.images.filter((row) => !row.blocked);
  const index = runnable.findIndex((row) => row.key === flow.image?.key);
  const allBlocked = flow.images.length > 0 && runnable.length === 0;
  const advice = flow.images.find((row) => row.verdict?.recommended_abi)
    ?.verdict?.recommended_abi;

  const choose = (row: ImageRow) => {
    patchDraft({ imageKey: row.key });
    patchCreation({ failure: null, createdId: null });
  };

  const start = (image: SystemImage) => {
    // A licence not accepted yet opens in the library, where it is read.
    const licence = licenceNeeded(image.license_id, ledger);
    if (licence) {
      openInLibrary(LIBRARY.licence, { id: licence });
      setPane("images");
      return;
    }
    patchDraft({ wanted: { pkg: image.package, key: imageKey(image) } });
    void startDownload(image.package, flow.sdkPath);
  };

  return (
    <Screen
      title={t("create.steps.version")}
      compact
      actions={<StepMeter step={3} />}
    >
      {!flow.sdkReady ? (
        <Group footer={t("create.version.sdkBody")}>
          <Row
            label={t("create.version.sdkTitle")}
            description={t("create.version.sdkAction")}
            onPress={() => openSetup({ for: "emulator" })}
          />
        </Group>
      ) : flow.imagesError ? (
        <Failure
          title={t("create.version.installedFailed")}
          command={IMAGES_COMMAND}
          message={flow.imagesError}
          action={t("create.retry")}
          onAction={flow.reloadImages}
        />
      ) : flow.imagesLoading ? (
        <Loading label={t("create.block.imagesLoading")} />
      ) : flow.images.length === 0 ? (
        <p className="text-muted px-5 pb-5 text-sm text-pretty">
          {t("create.version.noneInstalled")}
        </p>
      ) : (
        <Group
          title={t("create.version.installed")}
          footer={
            allBlocked && advice
              ? t("create.version.advice", { abi: advice })
              : flow.gpu?.is_software_fallback
                ? t("create.version.software", { mode: flow.gpu.mode })
                : undefined
          }
        >
          <div
            role="radiogroup"
            aria-label={t("create.version.installed")}
            onKeyDown={(event) =>
              radioKeys(event, runnable, index, choose, (row) => row.key)
            }
          >
            {flow.images.map((row) => (
              <InstalledRow
                key={row.key}
                row={row}
                checked={row.key === flow.image?.key}
                focusable={row.key === (flow.image?.key ?? runnable[0]?.key)}
                onSelect={() => choose(row)}
              />
            ))}
          </div>
        </Group>
      )}

      {flow.sdkReady ? (
        <Group
          title={t("create.version.download")}
          footer={
            listing?.unreachable
              ? t("create.version.unreachable")
              : (listing?.warning ?? undefined)
          }
        >
          {catalogue.state === "error" ? (
            <Failure
              title={t("create.version.catalogueFailed")}
              command={CATALOGUE_COMMAND}
              message={catalogue.error ?? ""}
              action={t("create.retry")}
              onAction={() => void reloadCatalogue()}
            />
          ) : listing === null ? (
            <Loading label={t("create.version.catalogueLoading")} />
          ) : offers.length === 0 ? (
            <Row
              label={t("create.version.nothingNew")}
              description={t("create.version.nothingNewBody")}
            />
          ) : (
            <>
              {shown.map((image) => (
                <OfferRow
                  key={image.package}
                  image={image}
                  job={byPackage[image.package]}
                  licence={licenceNeeded(image.license_id, ledger) !== null}
                  onStart={() => start(image)}
                />
              ))}
              {offers.length > OFFERS_SHOWN ? (
                <Row
                  label={
                    showAll
                      ? t("create.version.fewer")
                      : t("create.version.more", {
                          count: offers.length - OFFERS_SHOWN,
                        })
                  }
                  onPress={() => setShowAll((value) => !value)}
                  chevron={false}
                />
              ) : null}
            </>
          )}
        </Group>
      ) : null}

      <Group>
        <Row
          label={t("create.version.library")}
          description={t("create.version.libraryBody")}
          onPress={() => setPane("images")}
        />
      </Group>

      <Dock
        flow={flow}
        step="version"
        next={{ step: "details", label: t("create.steps.details") }}
      />
    </Screen>
  );
}

function InstalledRow({
  row,
  checked,
  focusable,
  onSelect,
}: {
  row: ImageRow;
  checked: boolean;
  focusable: boolean;
  onSelect: () => void;
}) {
  const { t } = useTranslation();
  const { image, verdict, blocked } = row;
  return (
    <ChoiceRow
      checked={checked}
      onSelect={onSelect}
      disabled={blocked}
      focusable={blocked ? false : focusable}
      dataKey={row.key}
      label={versionTitle(image, t)}
      description={
        blocked && verdict
          ? t("create.version.blocked", {
              abi: verdict.abi,
              arch: verdict.host_arch,
            })
          : imageLine(image, t)
      }
      detail={`API ${apiLevelLabel(image.api_level)}`}
    />
  );
}

/**
 * A version that is not installed. The row is its own download control:
 * a button, then a ring filling with the real bytes, then gone, because the
 * finished image moves up into the installed list already picked.
 */
function OfferRow({
  image,
  job,
  licence,
  onStart,
}: {
  image: SystemImage;
  job: InstallJob | undefined;
  /** True when the image's licence must be accepted first. */
  licence: boolean;
  onStart: () => void;
}) {
  const { t } = useTranslation();
  const name = versionTitle(image, t);
  const running = job !== undefined && !job.terminal;
  const failed = job?.outcome === "failed";

  let description: React.ReactNode = licence
    ? t("create.version.licenceFirst")
    : `API ${apiLevelLabel(image.api_level)} · ${imageLine(image, t)}`;
  let trailing: React.ReactNode = (
    <RoundButton
      label={
        licence
          ? t("create.version.licenceFor", { name })
          : t("create.version.get", { name })
      }
      onClick={onStart}
      className="bg-raised"
    >
      <Download className="size-[1.125rem]" />
    </RoundButton>
  );
  if (running && job) {
    description = (
      <span className="font-data" key={job.phase}>
        {progressLine(job, t)}
      </span>
    );
    trailing = (
      <>
        <Ring job={job} />
        <RoundButton
          label={t("create.version.cancel", { name })}
          disabled={job.cancelling}
          onClick={() => void cancelDownload(image.package)}
        >
          <Close className="size-4" />
        </RoundButton>
      </>
    );
  } else if (failed && job) {
    description = (
      <span className="text-ink break-words">
        {job.error ?? t("create.version.failed")}
      </span>
    );
    trailing = (
      <Pill size="sm" onClick={onStart}>
        {t("create.retry")}
      </Pill>
    );
  }

  return (
    <div className="group-row flex min-h-14 items-center gap-3 px-4 py-2.5">
      <span className="min-w-0 flex-1">
        <span className="text-ink block text-base leading-5">{name}</span>
        <span className="text-muted mt-0.5 block text-xs leading-4">
          {description}
        </span>
      </span>
      <span className="flex shrink-0 items-center gap-1">{trailing}</span>
    </div>
  );
}

const R = 11;
const C = 2 * Math.PI * R;

/** Bytes moved, as an arc. A dashed arc turns while the size is unknown. */
function Ring({ job }: { job: InstallJob }) {
  const fraction = jobFraction(job);
  return (
    <span className="relative grid size-9 place-items-center">
      <svg viewBox="0 0 28 28" className="size-7 -rotate-90" aria-hidden="true">
        <circle
          cx="14"
          cy="14"
          r={R}
          fill="none"
          stroke="var(--track)"
          strokeWidth="2.5"
        />
        {fraction === null ? (
          <circle
            cx="14"
            cy="14"
            r={R}
            fill="none"
            stroke="var(--ink)"
            strokeWidth="2.5"
            strokeLinecap="round"
            strokeDasharray={`${C * 0.22} ${C * 0.78}`}
            className="create-spin origin-center"
          />
        ) : (
          <circle
            cx="14"
            cy="14"
            r={R}
            fill="none"
            stroke="var(--ink)"
            strokeWidth="2.5"
            strokeLinecap="round"
            strokeDasharray={C}
            strokeDashoffset={C * (1 - fraction)}
            style={{ transition: "stroke-dashoffset 420ms var(--ease-out)" }}
          />
        )}
      </svg>
    </span>
  );
}

function progressLine(job: InstallJob, t: TFunction): string {
  switch (job.phase) {
    case "queued":
      return t("create.version.phase.queued");
    case "verify":
      return t("create.version.phase.verify");
    case "extract":
      return t("create.version.phase.extract");
    default: {
      const fraction = jobFraction(job);
      if (job.bytes === null || job.total === null || fraction === null) {
        return t("create.version.phase.download");
      }
      const parts = [
        formatPercent(fraction).trim(),
        `${formatBytes(job.bytes)} / ${formatBytes(job.total)}`,
      ];
      if (job.rate !== null) parts.push(formatRate(job.rate));
      return parts.join(" · ");
    }
  }
}

export function versionTitle(image: SystemImage, t: TFunction): string {
  const name =
    image.api_major !== null
      ? androidName(image.api_major)
      : `API ${apiLevelLabel(image.api_level)}`;
  return image.preview ? t("create.version.preview", { name }) : name;
}

/**
 * A plain level has no mark. A minor release, an SDK extension and a preview
 * say so in words, first in the line.
 */
function levelMark(image: SystemImage, t: TFunction): string | null {
  const kind = levelKind(image);
  return kind === "plain" || kind === "preview"
    ? null
    : t(`create.version.kind.${kind}`);
}

function imageLine(image: SystemImage, t: TFunction): string {
  const parts = [levelMark(image, t), tagLabel(image.tag, t), image.abi];
  if (image.size_bytes !== null) parts.push(formatBytes(image.size_bytes));
  return parts.filter(Boolean).join(" · ");
}

/**
 * One download offer per Android version: the variant this host runs
 * natively, with the fullest Google stack, for a handheld. Versions that
 * already have an installed handheld image are left out; Library has every
 * variant of every version.
 */
function bestPerVersion(
  images: readonly SystemImage[],
  verdicts: Record<string, AbiVerdict> | null,
  installed: readonly ImageRow[],
): SystemImage[] {
  const have = new Set(
    installed
      .filter((row) => !row.blocked && suitsHandheld(row.image.tag))
      .map((row) => apiLevelLabel(row.image.api_level)),
  );
  const support = (abi: string) =>
    (verdicts?.[abi] ?? knownVerdict(abi))?.support ?? "unknown";
  const best = new Map<string, SystemImage>();
  for (const image of images) {
    if (image.installed || !image.installable_here) continue;
    if (image.api_major === null || !suitsHandheld(image.tag)) continue;
    if (support(image.abi) === "unsupported") continue;
    const level = apiLevelLabel(image.api_level);
    if (have.has(level)) continue;
    const current = best.get(level);
    if (!current || rank(image, support) < rank(current, support)) {
      best.set(level, image);
    }
  }
  // Plain levels first, newest first; then the others, each marked.
  const order = ["plain", "minor", "extension", "preview"];
  return [...best.values()].sort((a, b) => {
    const kind = order.indexOf(levelKind(a)) - order.indexOf(levelKind(b));
    if (kind !== 0) return kind;
    const major = (b.api_major ?? 0) - (a.api_major ?? 0);
    if (major !== 0) return major;
    return apiLevelLabel(b.api_level).localeCompare(apiLevelLabel(a.api_level));
  });
}

function rank(
  image: SystemImage,
  support: (abi: string) => AbiVerdict["support"],
): number {
  const native = support(image.abi) === "native" ? 0 : 1;
  const wide = image.abi === "arm64-v8a" || image.abi === "x86_64" ? 0 : 1;
  return native * 1000 + wide * 100 + tagRank(image.tag);
}
