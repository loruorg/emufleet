"use client";

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import {
  DeviceGlass,
  type GlassState,
} from "@/components/onboarding/device-glass";
import {
  FailureCopy,
  fixKind,
  hostKind,
} from "@/components/onboarding/failure-copy";
import { LicenceSheet } from "@/components/onboarding/licence-sheet";
import { PlanRows } from "@/components/onboarding/plan-rows";
import {
  clearAutostart,
  closeSetup,
  hideSetup,
  openSetup,
  useLayerState,
} from "@/components/onboarding/store";
import { useHandoff } from "@/components/onboarding/use-handoff";
import { useSetupPreview } from "@/components/onboarding/use-setup-preview";
import { Pill } from "@/components/phone/screen";
import { plannedBytes, runProgress } from "@/components/phone/setup-model";
import {
  cancelSetup,
  type SetupRun,
  startSetup,
  useSetupRun,
} from "@/components/phone/setup-run";
import { useShell } from "@/components/shell/shell-context";
import { useDownloads } from "@/hooks/download-store";
import { useDevice } from "@/hooks/use-devices";
import { useMotionReduced } from "@/hooks/use-motion-preference";
import { useAppSettings } from "@/hooks/use-settings";
import { formatBytes, formatElapsed, formatRate } from "@/lib/format";
import type { SetupFailure } from "@/types/setup";

const LEAVE_MS = 260;

/**
 * First run, over the whole window: what downloads and its size, one button,
 * then the progress of every package and a fix for each failure. "Look
 * around" leaves it while setup runs; the fleet tab keeps a card to come
 * back. At the end the frame on this screen moves to the new device's screen
 * and hands over to its live picture.
 */
export function FirstRun() {
  const { sdk } = useShell();
  const layer = useLayerState();
  const run = useSetupRun();

  // Missing tools open the layer once; the user's "Look around" is kept.
  const autoOpened = useRef(false);
  useEffect(() => {
    if (sdk && !sdk.ready && !layer.opened && !layer.hidden) {
      autoOpened.current = true;
      openSetup();
    }
  }, [sdk, layer.opened, layer.hidden]);

  useReadyToast(run, layer.opened);

  const [mounted, setMounted] = useState(layer.opened);
  const box = useRef<HTMLDivElement>(null);
  const reduced = useMotionReduced();
  if (layer.opened && !mounted) setMounted(true);

  // Arrive from below; leave downwards into the tabs.
  useEffect(() => {
    const element = box.current;
    if (!element || reduced) {
      if (!layer.opened) setMounted(false);
      return;
    }
    if (layer.opened) {
      element.animate(
        [{ transform: "translate3d(0, 1.5rem, 0)" }, { transform: "none" }],
        { duration: 360, easing: "cubic-bezier(0.16, 1, 0.3, 1)" },
      );
      return;
    }
    const leave = element.animate(
      [{ transform: "none" }, { transform: "translate3d(0, 100%, 0)" }],
      {
        duration: LEAVE_MS,
        easing: "cubic-bezier(0.55, 0, 1, 0.45)",
        fill: "forwards",
      },
    );
    const done = () => setMounted(false);
    leave.finished.then(done, done);
  }, [layer.opened, reduced]);

  // Focus follows the layer: into its action when it opens, back to the
  // screen under it when it goes.
  useEffect(() => {
    if (layer.opened) {
      // Opened at launch: leave focus where the platform puts it.
      if (autoOpened.current) {
        autoOpened.current = false;
        return;
      }
      const id = requestAnimationFrame(() =>
        box.current
          ?.querySelector<HTMLElement>(".first-run-dock button:not(:disabled)")
          ?.focus({ preventScroll: true }),
      );
      return () => cancelAnimationFrame(id);
    }
    const focused = document.activeElement;
    if (focused && focused !== document.body && !box.current?.contains(focused))
      return;
    document
      .querySelector<HTMLElement>(
        '.tab-root[data-active="true"] .stack-layer:last-child [data-screen-title]',
      )
      ?.focus({ preventScroll: true });
  }, [layer.opened]);

  if (!mounted) return null;
  return (
    <div
      ref={box}
      className="first-run absolute inset-0 z-40 flex flex-col"
      inert={!layer.opened}
    >
      <div
        aria-hidden="true"
        className="first-run-ground bg-ground absolute inset-0"
      />
      <FirstRunBody />
    </div>
  );
}

function FirstRunBody() {
  const { t } = useTranslation();
  const { refresh, refreshSdk, sdk } = useShell();
  const { byPackage } = useDownloads();
  const run = useSetupRun();
  const settings = useAppSettings();
  const [image, setImage] = useState<string | null>(null);
  const [licenceOpen, setLicenceOpen] = useState(false);
  // A run's failure the user acted on ("Check again") stops showing.
  const [cleared, setCleared] = useState<SetupFailure | null>(null);

  const busy =
    run.phase === "running" ||
    run.phase === "cancelling" ||
    run.phase === "starting";
  const ready = run.phase === "ended" && run.end === "ready";
  const idle = !busy && !ready;
  const { preview, checking, recheck } = useSetupPreview(image, idle);

  const glass = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const handingOff = useHandoff(run, glass, content);

  const start = useCallback(() => {
    setCleared(null);
    void startSetup(image, settings.bootPolicy, async () => {
      await Promise.all([refreshSdk(), refresh()]);
    });
  }, [image, settings.bootPolicy, refresh, refreshSdk]);

  const chosen =
    preview?.images.find((choice) => choice.package === image) ??
    preview?.images.find((choice) => choice.default) ??
    null;
  // Between runs, what is still missing (the preview); during a run, the
  // run's own plan.
  const packages =
    idle && preview
      ? preview.packages
      : run.packages.length > 0
        ? run.packages
        : (preview?.packages ?? []);
  const size = plannedBytes(preview?.packages ?? []);
  const progress = runProgress(run, byPackage);

  const runFailure: SetupFailure | null =
    run.phase === "ended" && run.end === "failed"
      ? (run.failure ?? {
          kind: "other",
          message: run.message ?? "",
          needed_bytes: null,
          free_bytes: null,
        })
      : null;
  const failure: SetupFailure | null =
    (idle ? (preview?.blocker ?? null) : null) ??
    (runFailure && runFailure !== cleared ? runFailure : null);
  const failedJob = useMemo(
    () =>
      run.packages
        .map((pkg) => ({ pkg, job: byPackage[pkg.path] }))
        .find(({ job }) => job?.outcome === "failed") ?? null,
    [run.packages, byPackage],
  );

  const fix = useCallback(() => {
    if (!failure) return;
    if (failure === runFailure && !hostKind(fixKind(failure))) {
      start();
      return;
    }
    setCleared(runFailure);
    recheck();
  }, [failure, runFailure, start, recheck]);

  // "Start a phone" with nothing to download starts at once: there are no
  // sizes or licence to read first.
  const { autostart } = useLayerState();
  useEffect(() => {
    if (!autostart || !idle || !preview || checking) return;
    clearAutostart();
    if (!preview.blocker && preview.packages.length === 0) start();
  }, [autostart, idle, preview, checking, start]);

  // Back online: try again by itself.
  useEffect(() => {
    if (failure?.kind !== "network") return;
    const online = () => fix();
    window.addEventListener("online", online);
    return () => window.removeEventListener("online", online);
  }, [failure, fix]);

  const glassState: GlassState = failure
    ? "failed"
    : ready || run.phase === "starting"
      ? "ready"
      : busy && run.stage === "downloading" && progress
        ? "filling"
        : busy
          ? "checking"
          : "idle";

  const stageLine = busy
    ? run.phase === "starting"
      ? t("onboarding.stage.starting")
      : run.stage === "downloading" && progress
        ? progress.finishing
          ? t("onboarding.stage.unpacking")
          : [
              t("onboarding.bytes", {
                done: formatBytes(progress.bytes),
                total: formatBytes(progress.total),
              }),
              progress.rate ? formatRate(progress.rate) : null,
              progress.eta !== null
                ? t("onboarding.left", { time: formatElapsed(progress.eta) })
                : null,
            ]
              .filter(Boolean)
              .join(" · ")
        : t(
            `onboarding.stage.${run.stage === "idle" ? "checking_host" : run.stage}`,
          )
    : null;

  const deviceMark =
    failure?.kind === "device"
      ? "failed"
      : ready
        ? "done"
        : run.stage === "creating_device" || run.phase === "starting"
          ? "active"
          : "waiting";

  // With no plan yet (offline, or still reading) there is nothing to list,
  // except the device when the tools are already here.
  const showPlan =
    packages.length > 0 ||
    (sdk?.ready === true && preview !== null) ||
    checking;

  const startLabel =
    preview && preview.packages.length === 0
      ? t("onboarding.startNothing")
      : size !== null
        ? t("onboarding.start", { size: formatBytes(size) })
        : t("onboarding.startNoSize");

  return (
    <>
      <div
        ref={content}
        className="first-run-scroll relative min-h-0 flex-1 overflow-y-auto"
      >
        <div className="flex flex-col gap-6 px-5 pt-4 pb-6">
          <div className="first-run-glass relative z-10">
            <DeviceGlass
              ref={glass}
              state={glassState}
              fraction={progress?.fraction ?? 0}
            />
          </div>

          <div className="first-run-copy" aria-live="polite" data-handoff-fade>
            {failure ? (
              <FailureCopy
                failure={failure}
                stoppedAt={
                  failure.kind === "download" && failedJob
                    ? {
                        done: failedJob.job?.bytes ?? 0,
                        total: failedJob.pkg.size,
                      }
                    : null
                }
              />
            ) : (
              <div className="flex flex-col gap-2">
                <h2 className="font-display text-ink text-[1.875rem] leading-[2.125rem] uppercase">
                  {t("onboarding.title")}
                </h2>
                {stageLine ? (
                  <p className="font-data text-ink text-xs">{stageLine}</p>
                ) : (
                  <p className="text-muted text-sm text-pretty">
                    {sdk?.ready
                      ? t("onboarding.bodyFinish")
                      : t("onboarding.body")}
                  </p>
                )}
                {busy && progress ? (
                  <span className="meter mt-2" aria-hidden="true">
                    <span
                      className="meter-fill"
                      style={{ transform: `scaleX(${progress.fraction})` }}
                    />
                  </span>
                ) : null}
                {run.end === "cancelled" && idle ? (
                  <p className="text-muted text-sm">
                    {t("onboarding.cancelled")}
                  </p>
                ) : null}
              </div>
            )}
          </div>

          {showPlan ? (
            <section aria-label={t("onboarding.plan")} data-handoff-fade>
              <h3 className="text-muted px-3 pb-2 text-xs font-medium tracking-[0.06em] uppercase">
                {t("onboarding.plan")}
              </h3>
              {packages.length > 0 || preview ? (
                <PlanRows
                  packages={packages}
                  run={run}
                  jobs={byPackage}
                  running={busy}
                  images={idle ? (preview?.images ?? []) : []}
                  chosen={chosen}
                  onChoose={setImage}
                  deviceMark={deviceMark}
                  failedPackage={
                    failure?.kind === "download"
                      ? (failedJob?.pkg.path ?? null)
                      : null
                  }
                />
              ) : (
                <div className="inset-group">
                  <p className="text-muted flex min-h-12 items-center px-4 text-sm">
                    {checking
                      ? t("onboarding.reading")
                      : t("onboarding.startNoSize")}
                  </p>
                </div>
              )}
              {size !== null && idle ? (
                <p className="font-data text-muted flex justify-between px-3 pt-2 text-xs">
                  <span>
                    {t("onboarding.total")} {formatBytes(size)}
                  </span>
                  {preview?.free_bytes != null ? (
                    <span>
                      {t("onboarding.free", {
                        size: formatBytes(preview.free_bytes),
                      })}
                    </span>
                  ) : null}
                </p>
              ) : null}
            </section>
          ) : null}
        </div>
      </div>

      <div
        className="first-run-dock relative flex shrink-0 flex-col gap-3 px-5 pt-3 pb-5"
        data-handoff-fade
      >
        {handingOff ? null : failure ? (
          <Pill tone="solid" size="lg" onClick={fix} disabled={checking}>
            {t(`onboarding.fix.${fixKind(failure)}.action`)}
          </Pill>
        ) : idle ? (
          <>
            <Pill tone="solid" size="lg" onClick={start}>
              {startLabel}
            </Pill>
            <p className="text-muted text-center text-xs text-pretty">
              {t("onboarding.licence")}{" "}
              <button
                type="button"
                onClick={() => setLicenceOpen(true)}
                className="text-ink underline underline-offset-2"
              >
                {t("onboarding.readLicence")}
              </button>
            </p>
          </>
        ) : run.phase === "running" || run.phase === "cancelling" ? (
          <div className="flex gap-2">
            <Pill tone="soft" size="lg" className="flex-1" onClick={hideSetup}>
              {t("onboarding.lookAround")}
            </Pill>
            <Pill
              tone="ghost"
              size="lg"
              onClick={() => void cancelSetup()}
              disabled={run.phase === "cancelling"}
            >
              {run.phase === "cancelling"
                ? t("onboarding.cancelling")
                : t("onboarding.cancel")}
            </Pill>
          </div>
        ) : null}
      </div>
      <LicenceSheet open={licenceOpen} onOpenChange={setLicenceOpen} />
    </>
  );
}

/**
 * A run that ends while the layer is hidden says so in a toast with Open, so
 * nobody is moved off the screen they chose.
 */
function useReadyToast(run: SetupRun, opened: boolean) {
  const { t } = useTranslation();
  const { openDevice } = useShell();
  const seen = useRef<string | null>(null);
  const id = run.summary?.created_device_id ?? null;
  const name = useDevice(id)?.display_name ?? t("onboarding.deviceDetail");
  const ended = run.phase === "ended" && run.end === "ready";
  useEffect(() => {
    if (!ended || !id || seen.current === id) return;
    seen.current = id;
    // On screen, the hand-off shows the device; no toast.
    if (opened) return;
    toast(t("onboarding.readyToast", { name }), {
      action: {
        label: t("onboarding.readyOpen"),
        onClick: () => openDevice(id),
      },
    });
    closeSetup();
  }, [ended, id, opened, openDevice, t, name]);
}
