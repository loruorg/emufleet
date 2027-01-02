"use client";

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useMemo, useSyncExternalStore } from "react";

import {
  joinChanges,
  mergeChanges,
  putPhone,
  shownPhone,
} from "@/hooks/phones-model";
import {
  PHONE_EVENT,
  PHONE_MOVE_EVENT,
  PHONE_REMOVED_EVENT,
  type Phone,
  type PhoneChanges,
  type PhoneCommands,
  type PhoneCountry,
  type PhoneFailure,
  type PhoneModel,
  type PhoneMove,
} from "@/types/phones";

/**
 * The phones, the catalog of models and the phone that the Apps tab shows.
 *
 * One store for the whole window. It reads once, then the events of the
 * backend keep it current, so a change by an agent looks the same as one by
 * the user. A value that the user changes shows at once.
 */

interface PhonesState {
  phones: Phone[];
  models: PhoneModel[];
  countries: PhoneCountry[];
  /** True until the first read of the phones ends. */
  loading: boolean;
  error: string | null;
  /** The phone that the user looked at last. */
  chosen: string | null;
}

const CHOSEN_KEY = "emufleet.phone";

let state: PhonesState = {
  phones: [],
  models: [],
  countries: [],
  loading: true,
  error: null,
  chosen: null,
};
const SERVER = state;
const listeners = new Set<() => void>();

function set(patch: Partial<PhonesState>) {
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

/** What a rejected command carries. Anything else becomes the kind `other`. */
export function asPhoneFailure(cause: unknown): PhoneFailure {
  if (cause && typeof cause === "object" && "message" in cause) {
    const given = cause as Partial<PhoneFailure>;
    return {
      kind: given.kind ?? "other",
      message: String(given.message),
      path: given.path ?? null,
    };
  }
  return { kind: "other", message: String(cause), path: null };
}

async function call<K extends keyof PhoneCommands>(
  command: K,
  ...args: PhoneCommands[K]["args"] extends undefined
    ? []
    : [PhoneCommands[K]["args"]]
): Promise<PhoneCommands[K]["answer"]> {
  try {
    return await invoke<PhoneCommands[K]["answer"]>(command, args[0]);
  } catch (cause) {
    throw asPhoneFailure(cause);
  }
}

/* -------------------------------------------------------------------------
 * Events and reads
 * ---------------------------------------------------------------------- */

let started = false;
/** Gone from the screen, while the backend still closes and deletes them. */
const leaving = new Set<string>();

function start() {
  if (started || typeof window === "undefined") return;
  started = true;
  set({ chosen: readChosen() });
  const subscriptions = [
    listen<Phone>(PHONE_EVENT, ({ payload }) => receive(payload)),
    listen<string>(PHONE_REMOVED_EVENT, ({ payload }) => drop(payload)),
    listen<PhoneMove>(PHONE_MOVE_EVENT, ({ payload }) => move(payload)),
  ];
  for (const subscription of subscriptions) void subscription.catch(() => {});
  void Promise.allSettled(subscriptions).then(() => {
    void reloadPhones();
    void readCatalog();
  });
}

function readChosen(): string | null {
  try {
    return window.localStorage.getItem(CHOSEN_KEY);
  } catch {
    return null;
  }
}

export async function reloadPhones(): Promise<void> {
  try {
    const phones = await call("phones");
    set({
      phones: (Array.isArray(phones) ? phones : [])
        .filter((phone) => !leaving.has(phone.id))
        .map(drafted),
      loading: false,
      error: null,
    });
  } catch (cause) {
    set({ loading: false, error: asPhoneFailure(cause).message });
  }
}

async function readCatalog(): Promise<void> {
  const [models, countries] = await Promise.allSettled([
    call("phone_models"),
    call("phone_countries"),
  ]);
  set({
    models: models.status === "fulfilled" ? (models.value ?? []) : [],
    countries: countries.status === "fulfilled" ? (countries.value ?? []) : [],
  });
}

function receive(phone: Phone): Phone {
  if (!leaving.has(phone.id))
    set({ phones: putPhone(state.phones, drafted(phone)) });
  return phone;
}

function drop(id: string) {
  set({ phones: state.phones.filter((phone) => phone.id !== id) });
}

/** A step of a moving phone. It brings the place and nothing else. */
function move({ id, place, movement }: PhoneMove) {
  const phone = state.phones.find((entry) => entry.id === id);
  if (!phone) return;
  set({
    phones: putPhone(state.phones, {
      ...phone,
      movement,
      device: { ...phone.device, place },
    }),
  });
}

/* -------------------------------------------------------------------------
 * Changes
 * ---------------------------------------------------------------------- */

/**
 * What the user changed and the backend has not taken yet. A slider sends many
 * values: while one write runs, the next ones join into a single write.
 */
interface Draft {
  sent: PhoneChanges;
  next: PhoneChanges | null;
  run: Promise<void>;
}

const drafts = new Map<string, Draft>();

function drafted(phone: Phone): Phone {
  const draft = drafts.get(phone.id);
  if (!draft) return phone;
  const device = mergeChanges(phone.device, draft.sent);
  return {
    ...phone,
    device: draft.next ? mergeChanges(device, draft.next) : device,
  };
}

/** Change values. They show at once. Rejects with a `PhoneFailure`. */
export function changePhone(id: string, device: PhoneChanges): Promise<void> {
  const draft = drafts.get(id);
  if (draft) {
    draft.next = draft.next ? joinChanges(draft.next, device) : device;
    redraw(id);
    return draft.run;
  }
  const fresh: Draft = { sent: device, next: null, run: Promise.resolve() };
  drafts.set(id, fresh);
  redraw(id);
  fresh.run = send(id, fresh);
  return fresh.run;
}

function redraw(id: string) {
  const phone = state.phones.find((entry) => entry.id === id);
  if (phone) set({ phones: putPhone(state.phones, drafted(phone)) });
}

async function send(id: string, draft: Draft): Promise<void> {
  try {
    for (;;) {
      const phone = await call("phone_change", { id, device: draft.sent });
      if (!draft.next) {
        drafts.delete(id);
        receive(phone);
        return;
      }
      draft.sent = draft.next;
      draft.next = null;
      receive(phone);
    }
  } catch (cause) {
    // Refused: show what the backend has.
    drafts.delete(id);
    await reloadPhones();
    throw asPhoneFailure(cause);
  }
}

export async function createPhone(modelId: string): Promise<Phone> {
  const phone = receive(
    await call("phone_create", {
      modelId,
      name: null,
      variant: null,
      country: null,
    }),
  );
  choosePhone(phone.id);
  return phone;
}

export async function renamePhone(id: string, name: string): Promise<void> {
  receive(await call("phone_rename", { id, name }));
}

export async function resetPhone(id: string): Promise<void> {
  receive(await call("phone_reset", { id }));
}

export async function setPhoneCountry(
  id: string,
  country: string,
  options: { keepsPlace?: boolean } = {},
): Promise<void> {
  receive(
    await call("phone_set_country", {
      id,
      country,
      operator: null,
      keepsPlace: options.keepsPlace ?? false,
    }),
  );
}

export async function renewIdentifiers(id: string): Promise<void> {
  receive(await call("phone_new_identifiers", { id }));
}

export async function duplicatePhone(id: string): Promise<Phone> {
  const phone = receive(await call("phone_duplicate", { id, withApps: true }));
  choosePhone(phone.id);
  return phone;
}

/** It goes at once and comes back when the backend refuses. */
export async function removePhone(id: string): Promise<void> {
  leaving.add(id);
  drop(id);
  try {
    await call("phone_remove", { id });
  } catch (cause) {
    leaving.delete(id);
    await reloadPhones();
    throw cause;
  }
}

export async function setPhoneRoute(
  id: string,
  route: Phone["route"],
  follows: boolean,
): Promise<void> {
  receive(await call("phone_set_route", { id, route, follows }));
}

export async function followPhoneRoute(id: string): Promise<void> {
  receive(await call("phone_follow_route", { id }));
}

export async function startMovement(
  args: PhoneCommands["phone_move"]["args"],
): Promise<void> {
  receive(await call("phone_move", args));
}

export async function steerMovement(
  args: PhoneCommands["phone_movement"]["args"],
): Promise<void> {
  receive(await call("phone_movement", args));
}

export function readTrack(id: string): Promise<[number, number][]> {
  return call("phone_track", { id });
}

/** From now on the Apps tab shows this phone, and dropped apps go to it. */
export function choosePhone(id: string): void {
  if (state.chosen === id) return;
  set({ chosen: id });
  try {
    window.localStorage.setItem(CHOSEN_KEY, id);
  } catch {
    // A private window keeps the choice until it closes.
  }
}

/* -------------------------------------------------------------------------
 * Selectors
 * ---------------------------------------------------------------------- */

function usePhonesValue<T>(select: (current: PhonesState) => T): T {
  const snapshot = useCallback(() => select(state), [select]);
  const server = useCallback(() => select(SERVER), [select]);
  return useSyncExternalStore(subscribe, snapshot, server);
}

const selectPhones = (current: PhonesState) => current.phones;
const selectModels = (current: PhonesState) => current.models;
const selectCountries = (current: PhonesState) => current.countries;
const selectLoading = (current: PhonesState) => current.loading;
const selectError = (current: PhonesState) => current.error;
const selectShown = (current: PhonesState) =>
  shownPhone(current.phones, current.chosen);

/** Every phone, the oldest first. */
export function usePhones(): Phone[] {
  return usePhonesValue(selectPhones);
}

export function usePhone(id: string | null): Phone | null {
  const select = useCallback(
    (current: PhonesState) =>
      current.phones.find((phone) => phone.id === id) ?? null,
    [id],
  );
  return usePhonesValue(select);
}

/** The phone of the Apps tab. Null only before the first read. */
export function useShownPhone(): Phone | null {
  return usePhonesValue(selectShown);
}

export function readShownPhone(): Phone | null {
  return selectShown(state);
}

export function readPhone(id: string): Phone | null {
  return state.phones.find((phone) => phone.id === id) ?? null;
}

export function usePhonesLoading(): boolean {
  return usePhonesValue(selectLoading);
}

export function usePhonesError(): string | null {
  return usePhonesValue(selectError);
}

/** The catalog, in the order of a picker. */
export function usePhoneModels(): PhoneModel[] {
  return usePhonesValue(selectModels);
}

export function usePhoneModel(id: string | null): PhoneModel | null {
  const models = usePhoneModels();
  return useMemo(
    () => models.find((model) => model.id === id) ?? null,
    [models, id],
  );
}

export function usePhoneCountries(): PhoneCountry[] {
  return usePhonesValue(selectCountries);
}
