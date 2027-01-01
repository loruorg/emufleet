"use client";

import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import {
  addFiles,
  askRemove,
  changeOptions,
  chooseApps,
  launchApp,
  openOnDevice,
} from "@/components/compat/actions";
import { AppIcon } from "@/components/compat/app-icon";
import { APP_SCREEN } from "@/components/compat/app-screen";
import { problemBody, problemTitle } from "@/components/compat/problem-copy";
import { useLast } from "@/components/compat/use-last";
import { STEP_SCREEN } from "@/components/create/flow";
import { chooseHostPath } from "@/components/inspector/apps/dialogs";
import { openSetup, setSetupApp } from "@/components/onboarding/store";
import { Pill, Row } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Meter } from "@/components/ui/states";
import {
  type CompatProblem,
  cancelCompatSetup,
  dismissProblem,
  startCompatSetup,
  useCompatApp,
  useCompatProblem,
  useCompatStatus,
} from "@/hooks/use-compat";
import { useDevices } from "@/hooks/use-devices";
import { messageOf } from "@/hooks/use-fleet";
import { showErrorToast } from "@/lib/toast-utils";
import type { CompatOptions } from "@/types/compat";

/**
 * Something did not work, and it needs the user: one sentence and the button
 * that fixes it. It stays until it is read.
 */
export function ProblemSheet() {
  const live = useCompatProblem();
  const problem = useLast(live);
  return (
    <Dialog
      open={live !== null}
      onOpenChange={(open) => !open && live && dismissProblem(live)}
    >
      <DialogContent>
        {problem ? <Problem problem={problem} /> : null}
      </DialogContent>
    </Dialog>
  );
}

function Problem({ problem }: { problem: CompatProblem }) {
  const { t } = useTranslation();
  const { openDevice, show, sdk } = useShell();
  const app = useCompatApp(problem.appId);
  const devices = useDevices();
  const [picking, setPicking] = useState(false);
  const { failure } = problem;
  const name = app?.name ?? problem.name;
  const body = problemBody(failure);
  const done = () => dismissProblem(problem);

  const retry = () => {
    done();
    if (app) launchApp(app, openDevice);
    else void addFiles(problem.paths);
  };
  const again = (tone: "solid" | "soft") => (
    <Pill key="again" tone={tone} size="lg" className="w-full" onClick={retry}>
      {t("compat.problem.again")}
    </Pill>
  );

  const toEmulator = () => {
    if (!app) return;
    if (devices.length > 1) {
      setPicking(true);
      return;
    }
    done();
    if (devices.length === 1) void openOnDevice(app, devices[0].id, openDevice);
    else if (sdk?.ready) show("create", STEP_SCREEN.form);
    else openSetup({ for: "emulator" });
  };
  const emulator = (tone: "solid" | "soft") => (
    <Pill
      key="emulator"
      tone={tone}
      size="lg"
      className="w-full"
      onClick={toEmulator}
    >
      {t(
        devices.length > 0
          ? "compat.problem.emulator"
          : "compat.problem.makeEmulator",
      )}
    </Pill>
  );

  /** Change what stands in the way, then open the app with it. */
  const openWith = async (change: Partial<CompatOptions>) => {
    if (!app || !(await changeOptions(app, change))) return;
    done();
    launchApp({ ...app, options: { ...app.options, ...change } }, openDevice);
  };
  const fix = (
    key: string,
    tone: "solid" | "soft",
    label: string,
    run: () => void,
  ) => (
    <Pill key={key} tone={tone} size="lg" className="w-full" onClick={run}>
      {label}
    </Pill>
  );

  const actions = () => {
    switch (failure.kind) {
      case "folder_missing":
        return [
          fix("choose", "solid", t("compat.problem.chooseFolder"), async () => {
            const folder = await chooseHostPath(
              t("compat.problem.chooseFolder"),
              true,
            );
            if (folder) await openWith({ folder });
          }),
          fix("without", "soft", t("compat.problem.withoutFolder"), () =>
            openWith({ folder: null }),
          ),
        ];
      case "device_missing":
        return [
          fix("here", "solid", t("compat.problem.here"), () =>
            openWith({ target: { kind: "computer" } }),
          ),
          emulator("soft"),
        ];
      case "route_missing":
        return [
          fix("route", "solid", t("compat.problem.chooseRoute"), () => {
            done();
            if (app) show("apps", APP_SCREEN, { id: app.id });
          }),
          fix("direct", "soft", t("compat.problem.direct"), () =>
            openWith({ network: { kind: "computer" } }),
          ),
        ];
      case "setup_needed":
        return (
          <Pill
            tone="solid"
            size="lg"
            className="w-full"
            onClick={() => {
              done();
              if (app) setSetupApp(app.id);
              void startCompatSetup();
            }}
          >
            {t("compat.problem.setup")}
          </Pill>
        );
      case "missing_abi":
        return (
          <GetLibraries
            abi={failure.abi}
            onReady={retry}
            label={t("compat.problem.download")}
          />
        );
      case "unsupported":
        return app ? [emulator("solid"), again("soft")] : again("solid");
      case "browser_missing":
      case "crashed":
        return app ? [again("solid"), emulator("soft")] : again("solid");
      case "not_found":
        return [
          <Pill
            key="add"
            tone="solid"
            size="lg"
            className="w-full"
            onClick={async () => {
              const paths = await chooseApps();
              if (paths.length === 0) return;
              done();
              await addFiles(paths);
            }}
          >
            {t("compat.problem.addAgain")}
          </Pill>,
          app ? (
            <Pill
              key="remove"
              size="lg"
              data-destructive=""
              className="w-full"
              onClick={() => {
                done();
                void askRemove(app);
              }}
            >
              {t("compat.menu.remove")}
            </Pill>
          ) : null,
        ];
      default:
        return again("solid");
    }
  };

  if (picking && app) {
    return (
      <>
        <DialogHeader>
          <DialogTitle>{t("compat.problem.pick")}</DialogTitle>
          <DialogDescription className="sr-only">{name}</DialogDescription>
        </DialogHeader>
        <div className="-mx-4 flex min-h-0 flex-col overflow-y-auto">
          {devices.map((device) => (
            <Row
              key={device.id}
              label={device.display_name}
              onPress={() => {
                done();
                void openOnDevice(app, device.id, openDevice);
              }}
            />
          ))}
        </div>
      </>
    );
  }

  return (
    <>
      <DialogHeader className="gap-4">
        {app ? (
          <AppIcon name={app.name} icon={app.icon} className="size-14" />
        ) : null}
        <span>
          <DialogTitle className="break-words">
            {problemTitle(t, name, failure, app === null)}
          </DialogTitle>
          <DialogDescription
            className={body ? "mt-1.5 break-words" : "sr-only"}
          >
            {body ?? name}
          </DialogDescription>
        </span>
      </DialogHeader>
      <DialogFooter className="flex-col items-stretch">
        {actions()}
        {failure.detail ? <CopyDetails problem={problem} /> : null}
      </DialogFooter>
    </>
  );
}

/** Get the libraries of one more processor type, then try the app again. */
function GetLibraries({
  abi,
  label,
  onReady,
}: {
  abi: string | null;
  label: string;
  onReady: () => void;
}) {
  const { t } = useTranslation();
  const setup = useCompatStatus()?.setup;
  const [asked, setAsked] = useState(false);
  const running = asked && setup?.state === "running" ? setup : null;
  const failed = asked && setup?.state === "failed" ? setup.failure : null;
  const finished = asked && setup?.state === "done";

  useEffect(() => {
    if (!finished) return;
    setAsked(false);
    onReady();
  }, [finished, onReady]);

  if (running) {
    return (
      <div className="flex flex-col gap-4">
        <Meter
          value={
            running.stage === "download" && running.total > 0
              ? running.done / running.total
              : null
          }
          label={label}
        />
        <Pill
          size="lg"
          className="w-full"
          onClick={() => {
            setAsked(false);
            void cancelCompatSetup();
          }}
        >
          {t("common.buttons.cancel")}
        </Pill>
      </div>
    );
  }
  return (
    <>
      {failed ? (
        <p role="alert" className="text-ink text-sm text-pretty">
          {problemTitle(t, "", failed)} {problemBody(failed)}
        </p>
      ) : null}
      <Pill
        tone="solid"
        size="lg"
        className="w-full"
        onClick={() => {
          setAsked(true);
          void startCompatSetup(abi);
        }}
      >
        {failed ? t("compat.problem.again") : label}
      </Pill>
    </>
  );
}

function CopyDetails({ problem }: { problem: CompatProblem }) {
  const { t } = useTranslation();
  const app = useCompatApp(problem.appId);
  const [copied, setCopied] = useState(false);

  const copy = async () => {
    const lines = [
      app ? `${app.name} (${app.package} ${app.version})` : problem.name,
      `${problem.failure.kind}: ${problem.failure.message}`,
      problem.failure.detail,
    ];
    try {
      await writeText(lines.filter(Boolean).join("\n\n"));
      setCopied(true);
    } catch (cause) {
      showErrorToast(t("compat.problem.copyFailed"), messageOf(cause));
    }
  };

  return (
    <Pill
      tone="ghost"
      className="text-muted h-11 w-full"
      onClick={() => void copy()}
    >
      {t(copied ? "compat.problem.copied" : "compat.problem.copy")}
    </Pill>
  );
}
