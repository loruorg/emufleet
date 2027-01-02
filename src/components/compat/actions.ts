"use client";

import { readSetupApp, setSetupApp } from "@/components/onboarding/store";
import { askConfirm } from "@/components/shell/confirm";
import { isFailure, nameOfFile } from "@/hooks/compat-model";
import {
  addApps,
  copyApp,
  openApp,
  planApps,
  readCompatStatus,
  removeApp,
  renameApp,
  reportProblem,
  setAppOptions,
  startCompatSetup,
} from "@/hooks/use-compat";
import {
  choosePhone,
  readPhone,
  readShownPhone,
  reloadPhones,
} from "@/hooks/use-phones";
import i18n from "@/i18n";
import { chooseApks } from "@/lib/dialogs";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import type { CompatApp, CompatFailure, CompatOptions } from "@/types/compat";

/**
 * What a tap, a drop, a menu row and a palette command do. Each ends in the
 * store, so the grid, the sheet and the details show the same thing.
 */

/** The message of a rejected store call: a sentence of the backend. */
function messageOf(cause: unknown): string {
  return cause && typeof cause === "object" && "message" in cause
    ? String(cause.message)
    : String(cause);
}

/**
 * Open an app. While the Android files come, the app opens by itself at the
 * end, and a tap says which one. Without a download under way (it was stopped,
 * or failed) the tap starts it again.
 */
export function launchApp(app: CompatApp): void {
  const status = readCompatStatus();
  if (app.state === "stopped" && (app.settingUp || status?.ready === false)) {
    setSetupApp(app.id);
    if (status?.setup.state !== "running") void startCompatSetup();
    return;
  }
  void openApp(app.id);
}

/** Change options. A refused change is back on screen, with the reason. */
export async function changeOptions(
  app: CompatApp,
  change: Partial<CompatOptions>,
): Promise<boolean> {
  try {
    await setAppOptions(app.id, change);
    return true;
  } catch (cause) {
    showErrorToast(
      i18n.t("compat.options.failed", { name: app.name }),
      messageOf(cause),
    );
    return false;
  }
}

let choosing = false;

/**
 * Ask for the files of apps. The dialog of a busy system comes late, and a
 * second press meanwhile must not open another one.
 */
export async function chooseApps(): Promise<string[]> {
  if (choosing) return [];
  choosing = true;
  try {
    return await chooseApks(i18n.t("compat.add.choose"));
  } catch (cause) {
    showErrorToast(i18n.t("compat.add.noDialog"), messageOf(cause));
    return [];
  } finally {
    choosing = false;
  }
}

/** Say where an app is that its phone does not run, and show that phone. */
async function tellPhone(
  app: CompatApp,
  asked: string | null,
  follow: boolean,
): Promise<void> {
  if (!asked || asked === app.phoneId) return;
  // The answer can come before the news of a phone that was made for the app.
  if (!readPhone(app.phoneId)) await reloadPhones();
  const phone = readPhone(app.phoneId);
  if (!phone) return;
  if (follow) choosePhone(phone.id);
  showSuccessToast(
    i18n.t("compat.add.moved", { name: app.name, phone: phone.name }),
    i18n.t("compat.add.movedWhy"),
  );
}

/**
 * Add the files of one drop or one file dialog to a phone, without one to the
 * phone that is shown. Each app gets a place and is set up at once, with no
 * other press. The first app that waits for the
 * Android files opens when they are here; of several, none does.
 */
export async function addFiles(
  paths: string[],
  phoneId: string | null = readShownPhone()?.id ?? null,
): Promise<void> {
  if (paths.length === 0) return;
  const plan = await planApps(paths).catch((cause) => {
    showErrorToast(i18n.t("compat.add.unread"), messageOf(cause));
    return null;
  });
  if (!plan) return;
  const refused = [...plan.ignored];
  await Promise.all(
    plan.apps.map(async (files) => {
      const answer = await addApps(files, phoneId);
      if (!isFailure(answer)) {
        await tellPhone(answer.app, phoneId, plan.apps.length === 1);
        if (plan.apps.length === 1 && answer.app.settingUp && !readSetupApp()) {
          setSetupApp(answer.app.id);
        }
        if (answer.outcome !== "added") {
          showSuccessToast(
            i18n.t(`compat.add.${answer.outcome}`, { name: answer.app.name }),
          );
        }
        return;
      }
      if (answer.kind === "not_an_app") {
        refused.push(files[0]);
        return;
      }
      if (answer.kind === "cancelled") return;
      reportProblem({
        appId: null,
        name: nameOfFile(files[0]),
        failure: answer,
        paths: files,
        phoneId,
      });
    }),
  );
  if (refused.length > 0) showErrorToast(refusal(refused));
}

/** One short sentence for files that are no app. */
export function refusal(paths: readonly string[]): string {
  return i18n.t("compat.add.refused", {
    count: paths.length,
    name: paths[0]?.split(/[\\/]/).filter(Boolean).at(-1) ?? "",
  });
}

/** Ask, then remove. Resolves true when the app is gone. */
export async function askRemove(app: CompatApp): Promise<boolean> {
  const confirmed = await askConfirm({
    title: i18n.t("compat.remove.title", { name: app.name }),
    body: i18n.t(
      app.options.folder ? "compat.remove.bodyFolder" : "compat.remove.body",
    ),
    action: i18n.t("compat.remove.action"),
    destructive: true,
  });
  if (!confirmed) return false;
  try {
    await removeApp(app.id);
    return true;
  } catch (cause) {
    showErrorToast(
      i18n.t("compat.remove.failed", { name: app.name }),
      messageOf(cause),
    );
    return false;
  }
}

export async function changeName(app: CompatApp, name: string): Promise<void> {
  try {
    await renameApp(app.id, name);
  } catch (cause) {
    showErrorToast(
      i18n.t("compat.rename.failed", { name: app.name }),
      messageOf(cause),
    );
  }
}

/**
 * Put an app on another phone too, or with null on a new one. It comes without
 * its data. Resolves true when it is there.
 */
export async function putOnPhone(
  app: CompatApp,
  phoneId: string | null,
): Promise<boolean> {
  try {
    await copyApp(app.id, phoneId);
    return true;
  } catch (cause) {
    const failure = cause as CompatFailure;
    if (failure.kind === "wrong_processor")
      reportProblem({
        appId: app.id,
        name: app.name,
        failure,
        paths: [],
        phoneId,
      });
    else
      showErrorToast(
        i18n.t("compat.put.failed", { name: app.name }),
        failure.message,
      );
    return false;
  }
}
