"use client";

/**
 * What this machine can do, said first and said plainly.
 *
 * An unaccelerated host is the single most expensive thing a user can not know
 * about EmuFleet: every guest falls back to an emulated CPU, boots take minutes
 * and look exactly like a hang, and no amount of tuning in this app changes it.
 * So the settings root opens on the verdict and four facts (graphics, CPU,
 * memory, disk), and the whole measured report is one tap away on its own
 * screen.
 *
 * The root measures; the pushed report reads the same measurement through a
 * small store, so opening it never re-probes or flashes a second "measuring".
 * The report screen is always stacked over the root, so the root is mounted
 * whenever the report is.
 */

import type { TFunction } from "i18next";
import { motion } from "motion/react";
import { useEffect } from "react";
import { useTranslation } from "react-i18next";

import { Bolt, Disk, Fleet, Restart, Settings } from "@/components/icons";
import { Group, Pill, Row, Screen } from "@/components/phone/screen";
import {
  CopyButton,
  FactRow,
  Failed,
  PathText,
  Waiting,
} from "@/components/settings/primitives";
import { createKeyedStore } from "@/components/settings/signals";
import { useShell } from "@/components/shell/shell-context";
import type {
  HostReport as HostReportData,
  HostResource,
} from "@/hooks/use-host";
import { formatBytes, formatClock, NO_VALUE } from "@/lib/format";
import {
  DURATION,
  EASE,
  useMotionScale,
  useReveal,
  useTransitionFor,
} from "@/lib/motion";
import type {
  AccelState,
  EmulatorFeatures,
  HostCapabilities,
} from "@/types/host";
import { featureIsOn } from "@/types/host";

/** The flags this product's own behaviour depends on, in the order they matter. */
const WATCHED_FLAGS = [
  "DownloadableSnapshot",
  "Wifi",
  "WifiConfigurable",
  "VirtioWifi",
  "WiFiPacketStream",
] as const;

const KEY = "host";
const hostStore = createKeyedStore<HostResource>();

/** Publish the root's measurement for the pushed report to read. */
export function usePublishHost(resource: HostResource) {
  useEffect(() => {
    hostStore.set(KEY, resource);
  }, [resource]);
  useEffect(() => () => hostStore.clear(KEY), []);
}

/* -------------------------------------------------------------------------
 * Derived facts
 * ---------------------------------------------------------------------- */

/** The RAM line `emulator-check cpu-info` printed, when it printed one. */
function memoryOf(capabilities: HostCapabilities): string | null {
  return (
    capabilities.cpu_info.find((line) =>
      /\b(ram|memory|mem)\b|\b\d+\s?(gb|gib)\b/i.test(line),
    ) ?? null
  );
}

/** The processor name: the first cpu-info field that is not the RAM line. */
function cpuOf(capabilities: HostCapabilities): string | null {
  const memory = memoryOf(capabilities);
  return capabilities.cpu_info.find((line) => line !== memory) ?? null;
}

function verdictInk(state: AccelState): string {
  return state === "accelerated"
    ? "var(--running-ink)"
    : state === "not-accelerated"
      ? "var(--error-ink)"
      : "var(--muted)";
}

function verdictBody(state: AccelState, t: TFunction): string {
  return state === "accelerated"
    ? t("settings.host.acceleratedBody")
    : state === "not-accelerated"
      ? t("settings.host.notAcceleratedBody")
      : t("settings.host.unknownBody");
}

function imagesLine(report: HostReportData, t: TFunction): string {
  if (report.imagesError) return t("settings.host.imagesUnread");
  if (!report.images) return NO_VALUE;
  return `${t("settings.host.imagesCount", { count: report.images.count })} · ${formatBytes(report.images.bytes)}`;
}

/* -------------------------------------------------------------------------
 * The root's group
 * ---------------------------------------------------------------------- */

/** The verdict and four facts, then the door to the full report. */
export function HostGroup({ resource }: { resource: HostResource }) {
  const { t } = useTranslation();
  const { push } = useShell();
  const { report, loading, refresh } = resource;
  const capabilities = report.capabilities;

  if (!capabilities) {
    return (
      <Group title={t("settings.groups.host")}>
        <div className="group-row px-4 py-3.5">
          {loading ? (
            <Waiting>{t("settings.host.measuring")}</Waiting>
          ) : (
            <Failed
              title={t("settings.host.failed")}
              detail={t("settings.host.failedBody", {
                reason: report.capabilitiesError ?? "",
              })}
              action={t("settings.host.again")}
              onAction={() => void refresh()}
            />
          )}
        </div>
      </Group>
    );
  }

  const accel = capabilities.accel;
  const gpu = capabilities.gpu;
  const memory = memoryOf(capabilities);
  const cpu = cpuOf(capabilities);

  return (
    <Group
      title={t("settings.groups.host")}
      footer={verdictBody(accel.state, t)}
    >
      <FactRow
        icon={<Bolt className="size-5" />}
        label={t("settings.host.acceleration")}
        value={
          <span key={accel.state} className="tick-in inline-block">
            {accel.state === "accelerated"
              ? (accel.hypervisor ?? t("settings.state.on"))
              : accel.state === "not-accelerated"
                ? t("settings.host.accelNone")
                : t("settings.state.unknown")}
          </span>
        }
        title={accel.check_message ?? accel.reason}
        tone={verdictInk(accel.state)}
      />
      <FactRow
        icon={<Fleet className="size-5" />}
        label={t("settings.host.graphics")}
        value={
          gpu.is_software_fallback
            ? `${gpu.mode} · ${t("settings.host.software")}`
            : gpu.mode
        }
        title={gpu.reason}
        tone={gpu.is_software_fallback ? "var(--booting-ink)" : undefined}
      />
      <FactRow
        icon={<Settings className="size-5" />}
        label={t("settings.host.cpu")}
        value={
          cpu
            ? `${cpu} · ${capabilities.arch}`
            : `${capabilities.platform} · ${capabilities.arch}`
        }
      />
      <FactRow
        icon={<MemoryMark />}
        label={t("settings.host.memory")}
        value={memory ?? t("settings.host.notReported")}
      />
      <FactRow
        icon={<Disk className="size-5" />}
        label={t("settings.host.disk")}
        value={imagesLine(report, t)}
        title={report.imagesError ?? undefined}
      />
      <Row
        label={t("settings.host.fullReport")}
        detail={
          report.measuredAt
            ? t("settings.host.checkedAt", {
                time: formatClock(report.measuredAt),
              })
            : undefined
        }
        onPress={() => push("settings.host")}
      />
    </Group>
  );
}

/** A RAM stick in 1.5px line art: a board and four contacts. */
function MemoryMark() {
  return (
    <svg
      viewBox="0 0 20 20"
      className="size-5"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <rect x="2.5" y="6" width="15" height="7" rx="1.5" />
      <path d="M5.5 13v2.5M8.5 13v2.5M11.5 13v2.5M14.5 13v2.5M6 9h2M12 9h2" />
    </svg>
  );
}

/* -------------------------------------------------------------------------
 * The full report, pushed
 * ---------------------------------------------------------------------- */

export function HostReportScreen() {
  const { t } = useTranslation();
  const resource = hostStore.useValue(KEY);

  return (
    <Screen
      title={t("settings.host.title")}
      subtitle={
        resource?.report.measuredAt
          ? t("settings.host.checkedAt", {
              time: formatClock(resource.report.measuredAt),
            })
          : undefined
      }
    >
      {resource ? (
        <HostReportBody resource={resource} />
      ) : (
        <div className="px-5">
          <Waiting>{t("settings.host.measuring")}</Waiting>
        </div>
      )}
    </Screen>
  );
}

function HostReportBody({ resource }: { resource: HostResource }) {
  const { t } = useTranslation();
  const { sdk } = useShell();
  const { report, loading, refresh } = resource;
  const capabilities = report.capabilities;

  const again = (
    <div className="px-4 pb-2">
      <Pill
        tone="soft"
        size="lg"
        className="w-full"
        onClick={() => void refresh()}
        disabled={loading}
        aria-busy={loading || undefined}
      >
        <Restart className="size-4" />
        {loading ? t("settings.state.loading") : t("settings.host.again")}
      </Pill>
    </div>
  );

  if (!capabilities) {
    return (
      <>
        <div className="px-5 pb-6">
          {loading ? (
            <Waiting>{t("settings.host.measuring")}</Waiting>
          ) : (
            <Failed
              title={t("settings.host.failed")}
              detail={t("settings.host.failedBody", {
                reason: report.capabilitiesError ?? "",
              })}
            />
          )}
        </div>
        {again}
      </>
    );
  }

  const accel = capabilities.accel;
  const gpu = capabilities.gpu;
  const features = report.features;
  const memory = memoryOf(capabilities);
  const sdkPath = sdk?.sdk_path ?? sdk?.managed_path ?? "";

  return (
    <>
      <Verdict
        state={accel.state}
        hypervisor={accel.hypervisor}
        reason={accel.reason}
        checkMessage={accel.check_message}
      />

      <Group title={t("settings.groups.host")}>
        <FactRow
          label={t("settings.host.platform")}
          value={`${capabilities.platform} · ${capabilities.arch}`}
        />
        <FactRow
          stacked
          label={t("settings.host.cpu")}
          value={
            capabilities.cpu_info.length > 0
              ? capabilities.cpu_info.join(" · ")
              : t("settings.state.unknown")
          }
        />
        <FactRow
          label={t("settings.host.memory")}
          value={memory ?? t("settings.host.notReported")}
        />
        <FactRow
          label={t("settings.host.emulator")}
          value={capabilities.emulator_revision ?? t("settings.state.unknown")}
        />
        <FactRow
          label={t("settings.host.abi")}
          value={capabilities.recommended_abi ?? t("settings.state.unknown")}
        />
        <FactRow
          label={t("settings.host.userdata")}
          value={
            capabilities.userdata_is_qcow2 === null
              ? t("settings.state.unknown")
              : capabilities.userdata_is_qcow2
                ? t("settings.host.qcow2")
                : t("settings.host.rawImage")
          }
        />
      </Group>

      <Group
        title={t("settings.host.graphics")}
        footer={
          <>
            {gpu.reason} {t("settings.host.whyNotAuto")}: {gpu.why_not_auto}
          </>
        }
      >
        <FactRow
          label={t("settings.host.renderer")}
          value={
            gpu.is_software_fallback
              ? `${gpu.mode} · ${t("settings.host.software")}`
              : gpu.mode
          }
          tone={gpu.is_software_fallback ? "var(--booting-ink)" : undefined}
        />
        <FactRow
          label={t("settings.host.rendererHeadless")}
          value={gpu.headless_mode ?? gpu.mode}
        />
        <FactRow
          stacked
          label={t("settings.host.modes")}
          value={
            gpu.modes_enumerated
              ? gpu.supported_modes.join(" · ")
              : t("settings.state.unknown")
          }
        />
      </Group>

      {capabilities.warnings.length > 0 ? (
        <Group title={t("settings.host.warnings")}>
          {capabilities.warnings.map((warning) => (
            <div
              key={warning}
              className="group-row text-ink px-4 py-3 text-sm text-pretty"
            >
              {warning}
            </div>
          ))}
        </Group>
      ) : null}

      <Group
        title={t("settings.host.sdk")}
        footer={sdk?.ready ? undefined : t("settings.host.sdkNotReadyBody")}
      >
        <FactRow
          stacked
          label={t("settings.host.sdk")}
          value={sdkPath ? <PathText path={sdkPath} /> : NO_VALUE}
          title={sdkPath}
        >
          <CopyButton value={sdkPath} label={t("settings.storage.copySdk")} />
        </FactRow>
        {sdk && sdk.missing.length > 0 ? (
          <FactRow
            label={t("settings.host.sdkNotReady")}
            value={t("settings.host.sdkMissing", {
              parts: sdk.missing.join(", "),
            })}
            tone="var(--booting-ink)"
          />
        ) : null}
        <FactRow
          label={t("settings.host.images")}
          value={imagesLine(report, t)}
          title={report.imagesError ?? undefined}
        />
        <SupportRow report={report} />
      </Group>

      <Group
        title={t("settings.host.features")}
        footer={features?.source_path ?? features?.error ?? undefined}
      >
        <FactRow
          label={t("settings.host.featuresRead")}
          value={featuresLine(features, t)}
          tone={features?.loaded ? undefined : "var(--booting-ink)"}
        />
        {features?.loaded
          ? WATCHED_FLAGS.map((flag) => {
              const on = featureIsOn(features, flag);
              return (
                <FactRow
                  key={flag}
                  label={<span className="font-data text-sm">{flag}</span>}
                  value={
                    on === null
                      ? t("settings.state.unknown")
                      : on
                        ? t("settings.state.on")
                        : t("settings.state.off")
                  }
                  tone={on ? "var(--ink)" : "var(--muted)"}
                />
              );
            })
          : null}
      </Group>

      {again}
    </>
  );
}

/* -------------------------------------------------------------------------
 * The verdict
 * ---------------------------------------------------------------------- */

function Verdict({
  state,
  hypervisor,
  reason,
  checkMessage,
}: {
  state: AccelState;
  hypervisor: string | null;
  reason: string;
  checkMessage: string | null;
}) {
  const { t } = useTranslation();
  const reveal = useReveal({ y: 5 });
  const transition = useTransitionFor("layout");

  const tone =
    state === "accelerated"
      ? "var(--running)"
      : state === "not-accelerated"
        ? "var(--error)"
        : "var(--stopped)";

  const title =
    state === "accelerated"
      ? hypervisor
        ? t("settings.host.acceleratedTitle", { hypervisor })
        : t("settings.host.acceleratedTitleBare")
      : state === "not-accelerated"
        ? t("settings.host.notAcceleratedTitle")
        : t("settings.host.unknownTitle");

  return (
    <motion.div
      initial={reveal.initial}
      animate={reveal.animate}
      transition={transition}
      className="flex items-stretch gap-4 px-5 pb-6"
    >
      <VerdictBracket tone={tone} />
      <div className="min-w-0 flex-1 py-0.5">
        <p
          className="text-xl leading-snug font-semibold text-balance"
          style={{ color: verdictInk(state) }}
        >
          {title}
        </p>
        <p className="text-muted mt-1.5 text-sm text-pretty">
          {verdictBody(state, t)}
        </p>
        <p className="text-muted font-data mt-2 text-xs break-words">
          {checkMessage ?? reason}
        </p>
      </div>
    </motion.div>
  );
}

/**
 * The bracket, in the product's own geometry: cut in on a diagonal, run
 * straight down, kick back out at the base. It fills from the base when the
 * measurement lands, so the arrival of the answer is what you see move.
 */
function VerdictBracket({ tone }: { tone: string }) {
  const scale = useMotionScale();

  return (
    <span
      aria-hidden="true"
      className="relative block w-[7px] shrink-0 self-stretch"
      style={{
        minHeight: 56,
        background: "var(--track)",
        clipPath: BRACKET,
      }}
    >
      <motion.span
        className="absolute inset-0 block"
        style={{ background: tone }}
        initial={{ clipPath: "inset(100% 0 0 0)" }}
        animate={{ clipPath: "inset(0% 0 0 0)" }}
        transition={{
          duration: scale === 0 ? 0.001 : DURATION.fill,
          ease: [...EASE.out] as [number, number, number, number],
        }}
      />
    </span>
  );
}

/* Outer boundary of a 7px bracket stroke, then back along the inner one. */
const BRACKET = [
  "polygon(",
  "7px 0,",
  "0 7px,",
  "0 calc(100% - 7px),",
  "7px 100%,",
  "7px calc(100% - 3.4px),",
  "2.6px calc(100% - 7px),",
  "2.6px 7px,",
  "7px 3.4px",
  ")",
].join("");

/* -------------------------------------------------------------------------
 * Facts that carry their own state
 * ---------------------------------------------------------------------- */

function SupportRow({ report }: { report: HostReportData }) {
  const { t } = useTranslation();
  const support = report.support;

  if (report.supportError || !support) {
    return (
      <FactRow
        label={t("settings.host.support")}
        value={t("settings.state.unknown")}
        title={report.supportError ?? undefined}
      />
    );
  }

  const problems = [
    ...(support.emulator_available ? [] : [t("settings.host.noEmulatorBuild")]),
    ...(support.adb_arch_mismatch ? [t("settings.host.adbMismatch")] : []),
    ...support.blockers,
  ];

  return (
    <FactRow
      stacked
      label={t("settings.host.support")}
      value={
        problems.length > 0
          ? problems.join(" · ")
          : report.supportOffline
            ? t("settings.host.supportOffline")
            : t("settings.host.supportOk")
      }
      // A clean host steps DOWN to the running tone; problems hold the
      // loudest ink. In a monochrome system the ramp is the only voice.
      tone={problems.length > 0 ? "var(--error-ink)" : "var(--running-ink)"}
    />
  );
}

function featuresLine(features: EmulatorFeatures | null, t: TFunction): string {
  if (!features?.loaded) {
    return t("settings.host.featuresUnread");
  }
  return t("settings.host.featuresLoaded", {
    count: Object.keys(features.flags).length,
  });
}
