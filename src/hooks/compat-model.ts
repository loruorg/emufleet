/**
 * Pure rules for the library of apps.
 *
 * The backend sends one event for each app that is new or has changed. These
 * rules keep the old object when nothing changed, so a component that shows
 * one app renders again only when that app changes.
 */

import type {
  CompatApp,
  CompatFailure,
  CompatFailureKind,
} from "@/types/compat";

function sameJson(a: unknown, b: unknown): boolean {
  return a === b || JSON.stringify(a) === JSON.stringify(b);
}

/** The oldest app first, so a new one lands at the end of the grid. */
function byAge(a: CompatApp, b: CompatApp): number {
  return a.addedAt - b.addedAt || a.id.localeCompare(b.id);
}

/** The list with one app added or replaced. */
export function putApp(apps: CompatApp[], app: CompatApp): CompatApp[] {
  const at = apps.findIndex((entry) => entry.id === app.id);
  if (at < 0) return [...apps, app].sort(byAge);
  if (sameJson(apps[at], app)) return apps;
  const next = [...apps];
  next[at] = app;
  return next.sort(byAge);
}

export function dropApp(apps: CompatApp[], id: string): CompatApp[] {
  const next = apps.filter((app) => app.id !== id);
  return next.length === apps.length ? apps : next;
}

/**
 * A read of the whole library over the list on screen. An app in `touched`
 * had an event while the read ran, so the event is newer than the answer.
 */
export function mergeApps(
  apps: CompatApp[],
  read: CompatApp[],
  touched: ReadonlySet<string>,
): CompatApp[] {
  const known = new Map(apps.map((app) => [app.id, app]));
  const answered = new Set(read.map((app) => app.id));
  const next: CompatApp[] = [];
  for (const app of read) {
    const old = known.get(app.id);
    // Removed by an event while the read ran.
    if (touched.has(app.id) && !old) continue;
    next.push(old && (touched.has(app.id) || sameJson(old, app)) ? old : app);
  }
  for (const app of apps) {
    if (touched.has(app.id) && !answered.has(app.id)) next.push(app);
  }
  next.sort(byAge);
  const same =
    next.length === apps.length &&
    next.every((app, index) => app === apps[index]);
  return same ? apps : next;
}

/** The failure that `next` brings and `previous` did not have. */
export function newFailure(
  previous: CompatApp | undefined,
  next: CompatApp,
): CompatFailure | null {
  if (!next.failure || next.failure.kind === "cancelled") return null;
  if (!previous) return null;
  if (previous.state === "stopped" && sameJson(previous.failure, next.failure))
    return null;
  return next.failure;
}

/** A tap that waits for the first event of the backend. */
export type CompatIntent = "open" | "close";

/** The apps that are open, or will be because of a tap a moment ago. */
export function openApps(
  apps: readonly CompatApp[],
  intents: Readonly<Record<string, CompatIntent>>,
): CompatApp[] {
  return apps.filter((app) => {
    const intent = intents[app.id];
    if (intent) return intent === "open";
    return app.state === "running" || app.state === "starting";
  });
}

const KINDS: ReadonlySet<string> = new Set<CompatFailureKind>([
  "setup_needed",
  "missing_abi",
  "wrong_processor",
  "unsupported",
  "not_an_app",
  "crashed",
  "network",
  "disk_space",
  "cancelled",
  "not_found",
  "folder_missing",
  "device_missing",
  "route_missing",
  "browser_missing",
  "other",
]);

/** What a rejected command carries. Anything else becomes the kind `other`. */
export function asFailure(cause: unknown): CompatFailure {
  if (cause && typeof cause === "object" && "message" in cause) {
    const given = cause as Partial<CompatFailure>;
    return {
      kind: given.kind && KINDS.has(given.kind) ? given.kind : "other",
      message: String(given.message),
      abi: given.abi ?? null,
      phoneIds: given.phoneIds ?? [],
      detail: given.detail ?? null,
    };
  }
  return {
    kind: "other",
    message: String(cause),
    abi: null,
    phoneIds: [],
    detail: null,
  };
}

/** An answer of `addApps`: the app, or why there is none. */
export function isFailure<T extends object>(
  answer: T | CompatFailure,
): answer is CompatFailure {
  return "kind" in answer && "message" in answer;
}

/** The file name without its ending, for an app that is not read yet. */
export function nameOfFile(path: string): string {
  const file = path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;
  return file.replace(/\.(apk|apks|xapk|apkm|zip)$/i, "");
}
