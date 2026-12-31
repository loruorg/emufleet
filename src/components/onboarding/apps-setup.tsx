"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { Plus } from "@/components/icons";
import { chooseApks } from "@/components/inspector/apps/dialogs";
import {
  setupFraction,
  setupTimeLeft,
} from "@/components/onboarding/apps-progress";
import {
  DeviceGlass,
  type GlassState,
} from "@/components/onboarding/device-glass";
import { FixCopy } from "@/components/onboarding/failure-copy";
import { LicenceSheet } from "@/components/onboarding/licence-sheet";
import {
  clearAutostart,
  closeSetup,
  hideSetup,
  openSetup,
  setSetupApp,
  useLayerState,
} from "@/components/onboarding/store";
import { Pill, Row } from "@/components/phone/screen";
import { StatusDot } from "@/components/phone/status-dot";
import { useShell } from "@/components/shell/shell-context";
import { isFailure, nameOfFile } from "@/hooks/compat-model";
import {
  addApps,
  cancelCompatSetup,
  openApp,
  planApps,
  reportProblem,
  startCompatSetup,
  useCompatApp,
  useCompatApps,
  useCompatStatus,
} from "@/hooks/use-compat";
import { useFileDropClaim } from "@/lib/file-drop-claim";
import { formatBytes, formatElapsed, formatRate } from "@/lib/format";
import type { CompatFailure, CompatFailureKind } from "@/types/compat";

/** The failures with words and a fix of their own; the rest read as `other`. */
const FIXES: readonly CompatFailureKind[] = [
  "network",
  "disk_space",
  "unsupported",
];

function fixOf(failure: CompatFailure): string {
  return FIXES.includes(failure.kind) ? failure.kind : "other";
}

/** Add the chosen files. The last app that lands is the one that opens. */
async function addFirstApps(paths: string[]) {
  if (paths.length === 0) return;
  const groups = await planApps(paths).then(
    (plan) => (plan.apps.length > 0 ? plan.apps : [paths]),
    // `addApps` says what is wrong with them.
    () => [paths],
  );
  for (const files of groups) {
    const added = await addApps(files);
    if (isFailure(added)) {
      reportProblem({
        appId: null,
        name: nameOfFile(files[0]),
        failure: added,
        paths: files,
      });
    } else {
      setSetupApp(added.app.id);
    }
  }
}

/**
 * Setup of the apps: one button, and an app to open at the end. The app can be
 * chosen before or while the Android files download, so the wait ends in the
 * app and not in an empty screen.
 */
export function AppsSetup() {
  const { t } = useTranslation();
  const layer = useLayerState();
  const status = useCompatStatus();
  const apps = useCompatApps();
  const chosen = useCompatApp(layer.appId ?? "");
  const [licenceOpen, setLicenceOpen] = useState(false);
  const [over, setOver] = useState(false);

  const setup = status?.setup ?? { state: "idle" as const };
  const running = setup.state === "running" ? setup : null;
  const failure = setup.state === "failed" ? setup.failure : null;
  const ready = status?.ready === true && !running;
  const size = status?.downloadBytes ?? null;

  const start = useCallback(() => void startCompatSetup(), []);

  // A tap on an app that needs no download starts by itself: there is no size
  // or licence to read first.
  useEffect(() => {
    if (!layer.autostart || !status || running) return;
    clearAutostart();
    if (!status.ready && size === 0) start();
  }, [layer.autostart, status, running, size, start]);

  const choose = useCallback(async () => {
    await addFirstApps(await chooseApks(t("onboarding.apps.choose")));
  }, [t]);
  useFileDropClaim(layer.opened, {
    onOver: setOver,
    onDrop: (paths) => void addFirstApps(paths),
  });

  const fraction = running ? setupFraction(running) : 0;
  const glass: GlassState = failure
    ? "failed"
    : running
      ? "filling"
      : ready
        ? "ready"
        : "idle";

  const left = running ? setupTimeLeft(running) : null;
  const line = running
    ? running.offline
      ? t("onboarding.apps.offline")
      : running.stage === "download" && running.total > 0
        ? [
            t("onboarding.bytes", {
              done: formatBytes(running.done),
              total: formatBytes(running.total),
            }),
            running.rate ? formatRate(running.rate) : null,
            left !== null
              ? t("onboarding.left", { time: formatElapsed(left) })
              : null,
          ]
            .filter(Boolean)
            .join(" · ")
        : t(`onboarding.apps.stage.${running.stage}`)
    : null;

  const startLabel = chosen
    ? size
      ? t("onboarding.apps.startApp", {
          name: chosen.name,
          size: formatBytes(size),
        })
      : t("onboarding.apps.startAppNoSize", { name: chosen.name })
    : size
      ? t("onboarding.apps.start", { size: formatBytes(size) })
      : t("onboarding.apps.startNoSize");

  // The app that opens comes first; a few more show that they are here.
  const listed = [
    ...(chosen ? [chosen] : []),
    ...apps.filter((app) => app.id !== chosen?.id).slice(0, 3),
  ];

  return (
    <>
      <div className="first-run-scroll relative min-h-0 flex-1 overflow-y-auto">
        <div className="flex flex-col gap-6 px-5 pt-4 pb-6">
          <DeviceGlass
            state={glass}
            fraction={fraction}
            icon={chosen?.icon ?? null}
          />

          <div aria-live="polite">
            {failure ? (
              <FixCopy
                title={t(`onboarding.apps.fix.${fixOf(failure)}.title`)}
                body={
                  // Two servers take part, and the backend knows which one.
                  failure.kind === "network"
                    ? failure.message
                    : t(`onboarding.apps.fix.${fixOf(failure)}.body`)
                }
                hint={
                  failure.kind === "network"
                    ? t("onboarding.apps.fix.network.hint")
                    : null
                }
                detail={[failure.message, failure.detail]
                  .filter(Boolean)
                  .join("\n")}
              />
            ) : (
              <div className="flex flex-col gap-2">
                <h2 className="font-display text-ink text-[1.875rem] leading-[2.125rem] uppercase">
                  {ready
                    ? t("onboarding.apps.readyTitle")
                    : t("onboarding.apps.title")}
                </h2>
                {line ? (
                  <p className="font-data text-ink text-xs">{line}</p>
                ) : (
                  <p className="text-muted text-sm text-pretty">
                    {ready
                      ? t("onboarding.apps.readyBody")
                      : t("onboarding.apps.body")}
                  </p>
                )}
              </div>
            )}
          </div>

          <section aria-label={t("onboarding.apps.firstApp")}>
            <div
              className="inset-group transition-colors duration-200"
              data-over={over}
            >
              {listed.map((app) => (
                <Row
                  key={app.id}
                  icon={
                    app.icon ? (
                      <img src={app.icon} alt="" className="size-7" />
                    ) : (
                      <StatusDot status="stopped" />
                    )
                  }
                  label={app.name}
                  description={
                    app.id === chosen?.id
                      ? t("onboarding.apps.opensWhenReady")
                      : t("onboarding.apps.waits")
                  }
                  onPress={
                    app.id === chosen?.id
                      ? undefined
                      : () => setSetupApp(app.id)
                  }
                  chevron={false}
                />
              ))}
              <Row
                icon={<Plus className="size-5" />}
                label={
                  listed.length > 0
                    ? t("onboarding.apps.chooseAnother")
                    : t("onboarding.apps.choose")
                }
                description={
                  listed.length > 0 ? null : t("onboarding.apps.chooseBody")
                }
                className={over ? "bg-raised" : undefined}
                onPress={() => void choose()}
                chevron={false}
              />
            </div>
          </section>
        </div>
      </div>

      <div className="first-run-dock relative flex shrink-0 flex-col gap-3 px-5 pt-3 pb-5">
        {failure ? (
          <>
            <Pill tone="solid" size="lg" onClick={start}>
              {t(`onboarding.apps.fix.${fixOf(failure)}.action`)}
            </Pill>
            <Pill tone="ghost" size="lg" onClick={hideSetup}>
              {t("onboarding.lookAround")}
            </Pill>
          </>
        ) : running ? (
          <div className="flex gap-2">
            <Pill tone="soft" size="lg" className="flex-1" onClick={hideSetup}>
              {t("onboarding.lookAround")}
            </Pill>
            <Pill
              tone="ghost"
              size="lg"
              onClick={() => void cancelCompatSetup()}
            >
              {t("onboarding.cancel")}
            </Pill>
          </div>
        ) : ready ? (
          <>
            <Pill tone="solid" size="lg" onClick={() => void choose()}>
              {t("onboarding.apps.choose")}
            </Pill>
            <Pill tone="ghost" size="lg" onClick={closeSetup}>
              {t("onboarding.lookAround")}
            </Pill>
          </>
        ) : (
          <>
            <Pill
              tone="solid"
              size="lg"
              onClick={start}
              disabled={status === null}
              className="min-w-0"
            >
              <span className="truncate">{startLabel}</span>
            </Pill>
            <Pill
              tone="ghost"
              size="lg"
              onClick={() => openSetup({ for: "emulator" })}
            >
              {t("onboarding.apps.emulatorInstead")}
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
        )}
      </div>
      <LicenceSheet
        subject="apps"
        open={licenceOpen}
        onOpenChange={setLicenceOpen}
      />
    </>
  );
}

/**
 * When the files are ready, the chosen app opens, also when the user looks
 * around meanwhile. Without a chosen app the layer gives way to the library,
 * and a hidden setup says that it is done.
 */
export function useOpenAfterSetup() {
  const { t } = useTranslation();
  const { setTab } = useShell();
  const { subject, opened, hidden, appId } = useLayerState();
  const ready = useCompatStatus()?.ready ?? null;
  const filled = useCompatApps().length > 0;
  const before = useRef(ready);

  useEffect(() => {
    const was = before.current;
    before.current = ready;
    if (ready !== true) return;
    // The app was chosen on the finished screen, or setup ended just now.
    if (appId && subject === "apps" && (opened || was === false)) {
      closeSetup();
      setTab("apps");
      void openApp(appId);
      return;
    }
    if (was !== false || subject !== "apps") return;
    if (hidden) {
      closeSetup();
      toast(t("onboarding.apps.readyToast"));
    } else if (opened && filled) {
      // The apps of the library are the next thing to press.
      closeSetup();
      setTab("apps");
    }
  }, [ready, appId, subject, opened, hidden, filled, setTab, t]);
}
