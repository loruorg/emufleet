"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { addFiles, chooseApps } from "@/components/compat/actions";
import { FirstAppNote } from "@/components/compat/first-app-note";
import { Plus } from "@/components/icons";
import {
  setupFraction,
  setupTimeLeft,
} from "@/components/onboarding/apps-progress";
import {
  DeviceGlass,
  type GlassState,
} from "@/components/onboarding/device-glass";
import { FixCopy } from "@/components/onboarding/failure-copy";
import {
  closeSetup,
  hideSetup,
  setSetupApp,
  useLayerState,
} from "@/components/onboarding/store";
import { Pill, Row } from "@/components/phone/screen";
import { StatusDot } from "@/components/phone/status-dot";
import { useShell } from "@/components/shell/shell-context";
import {
  cancelCompatSetup,
  openApp,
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

/**
 * Setup of the apps. A dropped or chosen app is all it takes: the Android
 * files download at once, and the app opens at the end.
 */
export function AppsSetup() {
  const { t } = useTranslation();
  const layer = useLayerState();
  const status = useCompatStatus();
  const apps = useCompatApps();
  const chosen = useCompatApp(layer.appId ?? "");
  const [over, setOver] = useState(false);

  const setup = status?.setup ?? { state: "idle" as const };
  const running = setup.state === "running" ? setup : null;
  const failure = setup.state === "failed" ? setup.failure : null;
  const ready = status?.ready === true && !running;

  const start = useCallback(() => void startCompatSetup(), []);

  const choose = useCallback(async () => {
    await addFiles(await chooseApps());
  }, []);
  useFileDropClaim(layer.opened, {
    onOver: setOver,
    onDrop: (paths) => void addFiles(paths),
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
                      : listed.length > 0
                        ? t("onboarding.apps.stopped")
                        : t("onboarding.apps.body")}
                  </p>
                )}
              </div>
            )}
          </div>

          {listed.length > 0 ? (
            <section aria-label={t("onboarding.apps.firstApp")}>
              <div
                className="inset-group transition-colors duration-200"
                data-over={over}
              >
                {listed.map((app) => {
                  // An agent opens an app while the rest of setup still runs.
                  const isOpen = app.state === "running";
                  const isNext = app.id === chosen?.id;
                  return (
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
                        isOpen
                          ? t("compat.state.running")
                          : isNext
                            ? t("onboarding.apps.opensWhenReady")
                            : t("onboarding.apps.waits")
                      }
                      onPress={
                        isOpen
                          ? () => void openApp(app.id)
                          : isNext
                            ? undefined
                            : () => setSetupApp(app.id)
                      }
                      chevron={false}
                    />
                  );
                })}
                <Row
                  icon={<Plus className="size-5" />}
                  label={t("onboarding.apps.chooseAnother")}
                  className={over ? "bg-raised" : undefined}
                  onPress={() => void choose()}
                  chevron={false}
                />
              </div>
            </section>
          ) : null}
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
            {listed.length > 0 ? (
              <Pill tone="solid" size="lg" onClick={start}>
                {t("onboarding.apps.goOn")}
              </Pill>
            ) : (
              <Pill
                tone="solid"
                size="lg"
                onClick={() => void choose()}
                disabled={status === null}
                className={over ? "bg-signal" : undefined}
              >
                {t("onboarding.apps.choose")}
              </Pill>
            )}
            <Pill tone="ghost" size="lg" onClick={hideSetup}>
              {t("onboarding.lookAround")}
            </Pill>
            <FirstAppNote />
          </>
        )}
      </div>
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
  const { opened, hidden, appId } = useLayerState();
  const status = useCompatStatus();
  const ready = status?.ready ?? null;
  const state = status?.setup.state;
  const isDone = state === "done";
  // More is on its way for an app, or did not come, and this screen tells it.
  const hasNews = state === "running" || state === "failed";
  const waits = useCompatApp(appId)?.settingUp === true;
  const waited = useRef<string | null>(null);
  const filled = useCompatApps().length > 0;
  const before = useRef(ready);

  useEffect(() => {
    const was = before.current;
    before.current = ready;
    if (ready !== true) return;
    // The app was chosen on the finished screen, or setup ended just now.
    if (appId && (opened || was === false)) {
      if (opened) setTab("apps");
      closeSetup();
      void openApp(appId);
      return;
    }
    if (opened && filled && !hasNews) {
      // The apps of the library are the next thing to press, also when an
      // agent has added the first one.
      closeSetup();
      setTab("apps");
    } else if (hidden && was === false) {
      closeSetup();
      toast(t("onboarding.apps.readyToast"));
    }
  }, [ready, appId, opened, hidden, filled, hasNews, setTab, t]);

  // Android was ready before, and this app has waited for more.
  useEffect(() => {
    const had = waited.current;
    waited.current = waits ? appId : null;
    if (!appId || waits || had !== appId || !ready || !isDone) return;
    closeSetup();
    void openApp(appId);
  }, [appId, waits, ready, isDone]);
}
