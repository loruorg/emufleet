"use client";

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useSyncExternalStore } from "react";

import {
  asFailure,
  type CompatIntent,
  dropApp,
  mergeApps,
  nameOfFile,
  newFailure,
  openApps,
  putApp,
} from "@/hooks/compat-model";
import {
  COMPAT_APP_EVENT,
  COMPAT_PROBLEM_EVENT,
  COMPAT_REMOVED_EVENT,
  COMPAT_SETUP_EVENT,
  type CompatAdded,
  type CompatApp,
  type CompatCommands,
  type CompatFailure,
  type CompatLicence,
  type CompatOptions,
  type CompatPlan,
  type CompatReport,
  type CompatSetup,
  type CompatStatus,
} from "@/types/compat";

/**
 * The library of Android apps and the state of the Android files they need.
 *
 * One store for the whole window: it reads the library once, then the events
 * of the backend keep it current. A command never writes its own result into
 * a screen, so a change by an agent looks the same as one by the user.
 */

/** A file that is being added: it has a place in the grid before its name. */
interface CompatArrival {
  key: number;
  name: string;
}

/** Something that did not work and that the user has not read yet. */
export interface CompatProblem {
  /** The app in the library, or null for a file that was not added. */
  appId: string | null;
  name: string;
  failure: CompatFailure;
  /** The files to try again. */
  paths: string[];
  /** The phone that the app should go to, when it is about that. */
  phoneId?: string | null;
}

interface CompatState {
  apps: CompatApp[];
  status: CompatStatus | null;
  /** True until the first read of the library ends. */
  loading: boolean;
  error: string | null;
  intents: Readonly<Record<string, CompatIntent>>;
  arrivals: readonly CompatArrival[];
  /** The oldest first: the user reads them one after the other. */
  problems: readonly CompatProblem[];
  /** The app that landed last, so the grid shows where. */
  landed: string | null;
}

let state: CompatState = {
  apps: [],
  status: null,
  loading: true,
  error: null,
  intents: {},
  arrivals: [],
  problems: [],
  landed: null,
};
const SERVER = state;
const listeners = new Set<() => void>();

function set(patch: Partial<CompatState>) {
  const changed = (Object.keys(patch) as (keyof CompatState)[]).some(
    (key) => patch[key] !== state[key],
  );
  if (!changed) return;
  state = { ...state, ...patch };
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  start();
  return () => {
    listeners.delete(listener);
  };
}

function call<K extends keyof CompatCommands>(
  command: K,
  ...args: CompatCommands[K]["args"] extends undefined
    ? []
    : [CompatCommands[K]["args"]]
): Promise<CompatCommands[K]["answer"]> {
  return invoke<CompatCommands[K]["answer"]>(command, args[0]);
}

/** Google's license for the Android files. It comes from the internet. */
export function readCompatLicence(): Promise<CompatLicence> {
  return call("compat_licence");
}

/* -------------------------------------------------------------------------
 * Events and reads
 * ---------------------------------------------------------------------- */

let started = false;
/** Gone from the screen, while the backend still closes and deletes them. */
const leaving = new Set<string>();
/** Ids with an event since the running read began. */
let touched = new Set<string>();

function start() {
  if (started || typeof window === "undefined") return;
  started = true;
  const subscriptions = [
    listen<CompatApp>(COMPAT_APP_EVENT, ({ payload }) => receive(payload)),
    listen<string>(COMPAT_REMOVED_EVENT, ({ payload }) => {
      touched.add(payload);
      set({ apps: dropApp(state.apps, payload) });
      settle(payload);
      forgetProblem(payload);
    }),
    listen<CompatReport>(COMPAT_PROBLEM_EVENT, ({ payload }) =>
      reportProblem({ ...payload, paths: [] }),
    ),
    listen<CompatSetup>(COMPAT_SETUP_EVENT, ({ payload }) => {
      putSetup(payload);
      // The sizes and `ready` change only at the end of a run.
      if (payload.state !== "running") void reloadCompatStatus();
    }),
  ];
  for (const subscription of subscriptions) void subscription.catch(() => {});
  void Promise.allSettled(subscriptions).then(() => {
    void reloadCompat();
    void reloadCompatStatus();
  });
}

/**
 * What the user changed and the backend has not saved yet. It lies over what
 * the backend says, so an older answer never takes a newer choice back.
 */
interface Draft {
  change: Partial<Pick<CompatApp, "name" | "options">>;
  /** Writes on their way. They go one after the other. */
  writes: number;
  last: Promise<unknown>;
}

const drafts = new Map<string, Draft>();

function drafted(app: CompatApp): CompatApp {
  const draft = drafts.get(app.id);
  return draft ? { ...app, ...draft.change } : app;
}

async function write(
  id: string,
  change: Draft["change"],
  send: () => Promise<CompatApp>,
): Promise<void> {
  const app = state.apps.find((entry) => entry.id === id);
  if (!app) return;
  const draft: Draft = drafts.get(id) ?? {
    change: {},
    writes: 0,
    last: Promise.resolve(),
  };
  drafts.set(id, draft);
  draft.change = { ...draft.change, ...change };
  draft.writes += 1;
  set({ apps: putApp(state.apps, drafted(app)) });
  const answer = draft.last.then(send);
  draft.last = answer.catch(() => null);
  try {
    const saved = await answer;
    draft.writes -= 1;
    if (draft.writes === 0) drafts.delete(id);
    receive(saved);
  } catch (cause) {
    // Refused: show what the backend has.
    drafts.delete(id);
    await reloadCompat();
    throw asFailure(cause);
  }
}

function receive(given: CompatApp) {
  if (leaving.has(given.id)) return;
  const app = drafted(given);
  touched.add(app.id);
  const previous = state.apps.find((entry) => entry.id === app.id);
  const failure = newFailure(previous, app);
  set({ apps: putApp(state.apps, app) });
  // An event about something else, such as the size, is no answer to a tap.
  const answered =
    state.intents[app.id] === "open"
      ? app.state !== "stopped"
      : app.state !== "running";
  if (answered || failure) settle(app.id);
  if (failure) {
    reportProblem({ appId: app.id, name: app.name, failure, paths: [] });
  } else if (app.state === "running") {
    forgetProblem(app.id);
  }
}

/** Read the library again, also after a read error. */
export async function reloadCompat(): Promise<void> {
  touched = new Set();
  try {
    const read = await call("compat_apps");
    set({
      apps: mergeApps(
        state.apps,
        (Array.isArray(read) ? read : [])
          .filter((app) => !leaving.has(app.id))
          .map(drafted),
        touched,
      ),
      loading: false,
      error: null,
    });
  } catch (cause) {
    set({ loading: false, error: asFailure(cause).message });
  }
}

async function reloadCompatStatus(): Promise<void> {
  try {
    set({ status: (await call("compat_status")) ?? null });
  } catch (cause) {
    // Without a status the library still works, and a start says what is wrong.
    console.warn("compat_status failed", asFailure(cause).message);
  }
}

/* -------------------------------------------------------------------------
 * Setup
 * ---------------------------------------------------------------------- */

/**
 * Get the Android files, or with `abi` the libraries for one more processor
 * type. The button that calls this stands under the licence line.
 */
export async function startCompatSetup(
  abi: string | null = null,
): Promise<void> {
  // The end of an earlier run must not look like the end of this one.
  putSetup({
    state: "running",
    stage: "program",
    done: 0,
    total: 0,
    rate: null,
    offline: false,
  });
  try {
    await call("compat_setup", { acceptLicence: true, abi });
  } catch (cause) {
    putSetup({ state: "failed", failure: asFailure(cause) });
  }
}

function putSetup(setup: CompatSetup) {
  if (state.status) set({ status: { ...state.status, setup } });
}

export async function cancelCompatSetup(): Promise<void> {
  await call("compat_cancel_setup").catch(() => null);
  await reloadCompatStatus();
}

/* -------------------------------------------------------------------------
 * The library
 * ---------------------------------------------------------------------- */

let arrivalSerial = 0;

/** Hold a place in the grid while `work` brings the app for it. */
async function arrive<T>(name: string, work: () => Promise<T>): Promise<T> {
  arrivalSerial += 1;
  const key = arrivalSerial;
  set({ arrivals: [...state.arrivals, { key, name }] });
  try {
    return await work();
  } finally {
    set({ arrivals: state.arrivals.filter((entry) => entry.key !== key) });
  }
}

/** Add the files of one app to a phone. */
export async function addApps(
  paths: string[],
  phoneId: string | null,
): Promise<CompatAdded | CompatFailure> {
  try {
    return await arrive(nameOfFile(paths[0] ?? ""), async () => {
      const added = await call("compat_add", {
        paths,
        setUp: true,
        phoneId,
      });
      touched.add(added.app.id);
      set({ apps: putApp(state.apps, added.app), landed: added.app.id });
      return added;
    });
  } catch (cause) {
    return asFailure(cause);
  }
}

/** Group the files of one drop by app. */
export function planApps(paths: string[]): Promise<CompatPlan> {
  return call("compat_plan", { paths });
}

/** Show a problem. A newer one of the same app takes the place of the old. */
export function reportProblem(problem: CompatProblem): void {
  const others = state.problems.filter(
    (entry) => problem.appId === null || entry.appId !== problem.appId,
  );
  set({ problems: [...others, problem] });
}

/** The user has read it. */
export function dismissProblem(problem: CompatProblem): void {
  set({ problems: state.problems.filter((entry) => entry !== problem) });
}

function forgetProblem(appId: string) {
  if (!state.problems.some((entry) => entry.appId === appId)) return;
  set({ problems: state.problems.filter((entry) => entry.appId !== appId) });
}

/** The grid has shown where the app landed. */
export function clearLanded(id: string): void {
  if (state.landed === id) set({ landed: null });
}

function intend(id: string, intent: CompatIntent) {
  set({ intents: { ...state.intents, [id]: intent } });
}

function settle(id: string) {
  if (!(id in state.intents)) return;
  const { [id]: _, ...intents } = state.intents;
  set({ intents });
}

function fail(id: string, cause: unknown) {
  const failure = asFailure(cause);
  if (failure.kind === "cancelled") return;
  const name = state.apps.find((app) => app.id === id)?.name ?? "";
  reportProblem({ appId: id, name, failure, paths: [] });
}

/** What the user asked for last, for each app. */
const wishes = new Map<string, CompatIntent>();

/** Start an app, or bring the window of a running one to the front. */
export async function openApp(id: string): Promise<void> {
  forgetProblem(id);
  wishes.set(id, "open");
  intend(id, "open");
  try {
    await call("compat_open", { id });
    // The backend can take a close before the open of an earlier tap.
    if (wishes.get(id) === "close") await call("compat_close", { id });
  } catch (cause) {
    fail(id, cause);
  } finally {
    settle(id);
  }
}

export async function closeApp(id: string): Promise<void> {
  wishes.set(id, "close");
  intend(id, "close");
  try {
    await call("compat_close", { id });
  } catch (cause) {
    fail(id, cause);
  } finally {
    settle(id);
  }
}

/** Close an app and open it again, for options that wait for a start. */
export async function reopenApp(id: string): Promise<void> {
  await closeApp(id);
  await whenStopped(id);
  await openApp(id);
}

/** An app has 3 seconds to save its state, so a close is not instant. */
const CLOSE_LIMIT_MS = 10_000;

function whenStopped(id: string): Promise<void> {
  const stopped = () => {
    const app = state.apps.find((entry) => entry.id === id);
    return !app || app.state === "stopped";
  };
  if (stopped()) return Promise.resolve();
  return new Promise((resolve) => {
    const done = () => {
      window.clearTimeout(limit);
      off();
      resolve();
    };
    const limit = window.setTimeout(done, CLOSE_LIMIT_MS);
    const off = subscribe(() => {
      if (stopped()) done();
    });
  });
}

export async function closeAllApps(): Promise<void> {
  await Promise.all(
    openApps(state.apps, state.intents).map((app) => closeApp(app.id)),
  );
}

export function hasOpenApps(): boolean {
  return openApps(state.apps, state.intents).length > 0;
}

/**
 * Remove an app. Its icon goes at once and comes back when the backend
 * refuses. Rejects with a `CompatFailure`.
 */
export async function removeApp(id: string): Promise<void> {
  leaving.add(id);
  touched.add(id);
  forgetProblem(id);
  set({ apps: dropApp(state.apps, id) });
  try {
    await call("compat_remove", { id });
  } catch (cause) {
    leaving.delete(id);
    await reloadCompat();
    throw asFailure(cause);
  }
}

/**
 * Put an app on another phone too, or with null on a new one. Rejects with a
 * `CompatFailure`.
 */
export async function copyApp(
  id: string,
  phoneId: string | null,
): Promise<void> {
  try {
    const app = await call("compat_duplicate", { id, phoneId });
    touched.add(app.id);
    set({ apps: putApp(state.apps, app), landed: app.id });
  } catch (cause) {
    throw asFailure(cause);
  }
}

/** The new name shows at once. Rejects with a `CompatFailure`. */
export function renameApp(id: string, name: string): Promise<void> {
  return write(id, { name }, () => call("compat_rename", { id, name }));
}

/** The new values show at once. Rejects with a `CompatFailure`. */
export async function setAppOptions(
  id: string,
  change: Partial<CompatOptions>,
): Promise<void> {
  const app = state.apps.find((entry) => entry.id === id);
  if (!app) return;
  const options = { ...app.options, ...change };
  await write(id, { options }, () =>
    call("compat_set_options", { id, options }),
  );
}

/* -------------------------------------------------------------------------
 * Selectors
 * ---------------------------------------------------------------------- */

function useCompatValue<T>(select: (current: CompatState) => T): T {
  const snapshot = useCallback(() => select(state), [select]);
  const server = useCallback(() => select(SERVER), [select]);
  return useSyncExternalStore(subscribe, snapshot, server);
}

const selectStatus = (current: CompatState) => current.status;
const selectApps = (current: CompatState) => current.apps;
const selectLoading = (current: CompatState) => current.loading;
const selectError = (current: CompatState) => current.error;
const selectArrivals = (current: CompatState) => current.arrivals;
const selectProblem = (current: CompatState) => current.problems[0] ?? null;
const selectLanded = (current: CompatState) => current.landed;

/** Null until the first answer. */
export function useCompatStatus(): CompatStatus | null {
  return useCompatValue(selectStatus);
}

/** Every app of the library, the oldest first. */
export function useCompatApps(): CompatApp[] {
  return useCompatValue(selectApps);
}

/** One app, or null. Renders again only when that app changes. */
export function useCompatApp(id: string | null): CompatApp | null {
  const select = useCallback(
    (current: CompatState) =>
      id ? (current.apps.find((app) => app.id === id) ?? null) : null,
    [id],
  );
  return useCompatValue(select);
}

export function useCompatLoading(): boolean {
  return useCompatValue(selectLoading);
}

export function useCompatError(): string | null {
  return useCompatValue(selectError);
}

/** What the last tap on this app asked for, until the backend answers. */
export function useCompatIntent(id: string): CompatIntent | null {
  const select = useCallback(
    (current: CompatState) => current.intents[id] ?? null,
    [id],
  );
  return useCompatValue(select);
}

export function useCompatArrivals(): readonly CompatArrival[] {
  return useCompatValue(selectArrivals);
}

export function useCompatProblem(): CompatProblem | null {
  return useCompatValue(selectProblem);
}

export function useCompatLanded(): string | null {
  return useCompatValue(selectLanded);
}

/** The library now, for palette commands and events. */
export function readCompatApps(): CompatApp[] {
  return state.apps;
}

export function readCompatStatus(): CompatStatus | null {
  return state.status;
}
