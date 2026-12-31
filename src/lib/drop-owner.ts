import type { Route, TabId } from "@/components/shell/shell-context";

/**
 * Two listeners hear each file that is dropped on the main window: the one
 * for emulators and the one for apps. Both ask here, so exactly one takes it.
 */
export type DropOwner = "devices" | "apps";

/** Screens with emulators on them. */
const DEVICE_SCREENS: ReadonlySet<string> = new Set([
  "device",
  "section",
  "wall",
]);

export function dropOwner(
  tab: TabId,
  stack: readonly Pick<Route, "screen">[],
  selectedCount: number,
): DropOwner {
  if (tab !== "fleet") return "apps";
  // A selection of several emulators is on screen, with its own actions.
  if (selectedCount > 1) return "devices";
  return stack.some((route) => DEVICE_SCREENS.has(route.screen))
    ? "devices"
    : "apps";
}
