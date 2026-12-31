/**
 * What a key does to a device window. F11 turns full screen on and off, and
 * Esc leaves it. On macOS, ⌘W closes the window and ⌘M minimizes it. Every
 * other key goes to the device.
 */
export type WindowKeyAction =
  "toggleFullScreen" | "leaveFullScreen" | "close" | "minimize" | null;

export function windowKeyAction(
  event: { key: string; metaKey: boolean },
  fullScreen: boolean,
  mac: boolean,
): WindowKeyAction {
  if (event.key === "F11") return "toggleFullScreen";
  if (event.key === "Escape" && fullScreen) return "leaveFullScreen";
  if (mac && event.metaKey) {
    const key = event.key.toLowerCase();
    if (key === "w") return "close";
    if (key === "m") return "minimize";
  }
  return null;
}
