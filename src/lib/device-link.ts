/**
 * A quick check that typed text can be a link, so Open is offered only when
 * it can work: a scheme, then more text, and no spaces. The backend checks the
 * link again (`src-tauri/src/extras/link.rs`) before it reaches a device.
 */
const SCHEME = /^[a-z][a-z0-9+.-]*:\S+$/i;

export function looksLikeLink(text: string): boolean {
  return SCHEME.test(text.trim());
}
