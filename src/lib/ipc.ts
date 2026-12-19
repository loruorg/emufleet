import { invoke } from "@tauri-apps/api/core";

/**
 * The one way a list is read from the backend.
 *
 * `invoke` is typed by the caller, not by the wire, so a command that answers
 * `null` — an older backend, a command that has not shipped yet, a webview with
 * no Tauri behind it at all — hands back a value TypeScript still believes is an
 * array. Every `.length` and `.map` on it then throws, and because the throw
 * happens during render it takes the whole surface down rather than the one row
 * that could not be read. That is exactly how the settings pane died on a
 * missing `list_device_streams`.
 *
 * This guarantees an array. A command that genuinely fails still rejects, so a
 * caller that wants to say "the read failed" still can; only a successful answer
 * that is not a list is flattened to an empty one.
 */
export async function invokeList<T>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T[]> {
  const value = await invoke<T[] | null>(command, args);
  return Array.isArray(value) ? value : [];
}
