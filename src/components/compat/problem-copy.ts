import type { TFunction } from "i18next";

import type { CompatFailure, CompatFailureKind } from "@/types/compat";

/** Failures with a sentence of their own. The rest show the backend's. */
const KNOWN: ReadonlySet<CompatFailureKind> = new Set([
  "setup_needed",
  "missing_abi",
  "wrong_processor",
  "unsupported",
  "crashed",
  "network",
  "disk_space",
  "not_found",
  "folder_missing",
  "route_missing",
  "browser_missing",
]);

/** Kinds with more than one cause: the backend's sentence names it. */
const EXPLAINED: ReadonlySet<CompatFailureKind> = new Set([
  "network",
  "disk_space",
  "browser_missing",
  "unsupported",
  "wrong_processor",
]);

/** What went wrong, in one plain sentence. */
export function problemTitle(
  t: TFunction,
  name: string,
  failure: CompatFailure,
  adding = false,
): string {
  if (KNOWN.has(failure.kind)) {
    return t(`compat.problem.${failure.kind}`, { name });
  }
  return t(adding ? "compat.problem.notAdded" : "compat.problem.notOpened", {
    name,
  });
}

/** The same under the name of the app, where the name would be said twice. */
export function problemNote(t: TFunction, failure: CompatFailure): string {
  return t(
    KNOWN.has(failure.kind)
      ? `compat.problem.note.${failure.kind}`
      : "compat.state.failed",
  );
}

/** The backend's own sentence, where it says more than the title. */
export function problemBody(failure: CompatFailure): string | null {
  return EXPLAINED.has(failure.kind) || !KNOWN.has(failure.kind)
    ? failure.message
    : null;
}
