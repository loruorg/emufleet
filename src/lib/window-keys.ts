/**
 * What a key does to a device window. F11 turns full screen on and off, and
 * Esc leaves it. Every other key goes to the device.
 */
export type WindowKeyAction = "toggleFullScreen" | "leaveFullScreen" | null;

export function windowKeyAction(
  key: string,
  fullScreen: boolean,
): WindowKeyAction {
  if (key === "F11") return "toggleFullScreen";
  if (key === "Escape" && fullScreen) return "leaveFullScreen";
  return null;
}
