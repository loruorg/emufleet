/**
 * One sentence out of whatever a command rejected with.
 *
 * The commands behind these surfaces do not agree on a failure shape: the
 * devsettings ones throw a plain string written for display, the nettools ones
 * throw a `NetError` object whose `message` is the sentence and whose `kind`
 * is for branching. `String(netError)` is `"[object Object]"`, which is how an
 * error message becomes useless, so nothing here calls it directly.
 */
export function reasonOf(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  if (typeof error === "object" && error !== null) {
    const message = (error as { message?: unknown }).message;
    if (typeof message === "string" && message.length > 0) return message;
    try {
      return JSON.stringify(error);
    } catch {
      return String(error);
    }
  }
  return String(error);
}
