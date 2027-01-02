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
  putOnPhone,
} from "@/components/compat/actions";
import { AppIcon } from "@/components/compat/app-icon";
import { problemBody, problemTitle } from "@/components/compat/problem-copy";
import { useLast } from "@/components/compat/use-last";
import { setSetupApp } from "@/components/onboarding/store";
import { Pill } from "@/components/phone/screen";
import { PHONE_SCREENS } from "@/components/phones/screens";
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
import { choosePhone, usePhone, usePhones } from "@/hooks/use-phones";
import { chooseHostPath } from "@/lib/dialogs";
import { messageOf } from "@/lib/message";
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
  const { show } = useShell();
  const app = useCompatApp(problem.appId);
  const phones = usePhones();
  const target = usePhone(problem.phoneId ?? app?.phoneId ?? null);
  const { failure } = problem;
  const name = app?.name ?? problem.name;
  const body = problemBody(failure);
  const done = () => dismissProblem(problem);

  const retry = () => {
    done();
    if (app) launchApp(app);
    else void addFiles(problem.paths);
  };
  const again = (tone: "solid" | "soft") => (
    <Pill key="again" tone={tone} size="lg" className="w-full" onClick={retry}>
      {t("compat.problem.again")}
    </Pill>
  );

  /** Change what stands in the way, then open the app with it. */
  const openWith = async (change: Partial<CompatOptions>) => {
    if (!app || !(await changeOptions(app, change))) return;
    done();
    launchApp({ ...app, options: { ...app.options, ...change } });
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
      case "route_missing":
        return [
          fix("route", "solid", t("compat.problem.chooseRoute"), () => {
            done();
            if (app) show("apps", PHONE_SCREENS.internet, { id: app.phoneId });
          }),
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
      case "wrong_processor":
        // No model runs it, so a new phone would not help.
        if (failure.phoneIds.length === 0)
          return fix("add", "solid", t("compat.add.choose"), async () => {
            const paths = await chooseApps();
            if (paths.length === 0) return;
            done();
            await addFiles(paths);
          });
        return [
          ...phones
            .filter((phone) => failure.phoneIds.includes(phone.id))
            .slice(0, 3)
            .map((phone, index) =>
              fix(
                phone.id,
                index === 0 ? "solid" : "soft",
                t("compat.problem.putOn", { name: phone.name }),
                () => {
                  done();
                  choosePhone(phone.id);
                  if (app) void putOnPhone(app, phone.id);
                  else void addFiles(problem.paths, phone.id);
                },
              ),
            ),
          fix("phone", "soft", t("phones.new.action"), () => {
            done();
            show("phones", PHONE_SCREENS.new);
          }),
        ];
      case "unsupported":
        return again("soft");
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

  return (
    <>
      <DialogHeader className="gap-4">
        {app ? (
          <AppIcon name={app.name} icon={app.icon} className="size-14" />
        ) : null}
        <span>
          <DialogTitle className="break-words">
            {failure.kind === "wrong_processor" && target
              ? t("compat.problem.notFor", { name, phone: target.name })
              : problemTitle(t, name, failure, app === null)}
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
