"use client";

import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useRef,
  useState,
} from "react";
import type { IconName } from "@/components/icons";
import {
  createRegistry,
  type RegistryEntry,
} from "@/components/shell/registry";
import { refreshFleet, useDevice, useDeviceIdsKey } from "@/hooks/use-devices";
import type { Device } from "@/types/device";
import type { SdkStatus } from "@/types/sdk";

/* -------------------------------------------------------------------------
 * Panes — what the icon rail switches between
 * ---------------------------------------------------------------------- */

export interface PaneEntry extends RegistryEntry {
  /** The bare mark shown in the rail. No label, no tile. */
  icon: IconName;
  /** Accessible name and palette title. Never rendered in the rail. */
  label: string;
  /** Rendered inside the canvas frame. Kept mounted once first shown. */
  render: () => React.ReactNode;
  /** Pinned to the bottom of the rail rather than the top. */
  footer?: boolean;
  /**
   * True when `render` draws its own `<Screen>`. Otherwise the phone frame
   * wraps the pane in one titled with `label`.
   */
  screen?: boolean;
}

/** Register a canvas pane. `order` 10/20/30… keeps the rail predictable. */
export const panes = createRegistry<PaneEntry>();

/* -------------------------------------------------------------------------
 * Inspector sections — one scrollable column, progressive disclosure
 * ---------------------------------------------------------------------- */

export interface InspectorSectionEntry extends RegistryEntry {
  /** Shown on the section's own header row. Keep it to one or two words. */
  title: string;
  /** Body. Rendered only while the section is open. */
  render: (device: Device) => React.ReactNode;
  /**
   * A short live readout on the header row, right-aligned, in the data face.
   * Shown whether the section is open or closed — this is what makes a closed
   * section still worth having on screen.
   */
  summary?: (device: Device) => React.ReactNode;
  /** Hide the section entirely for devices it cannot apply to. */
  visible?: (device: Device) => boolean;
  /** Open on first sight. At most two sections should set this. */
  defaultOpen?: boolean;
}

export const inspectorSections = createRegistry<InspectorSectionEntry>();

/**
 * Where a section sits in the one column, by what it is ABOUT.
 *
 * Nine surfaces register into this column and none of them can see the others.
 * When each picked its own `order: 20/30/40` the result was a scrambled read:
 * identity, then battery, then hardware, then checkpoints, then network. The
 * bands fix the reading order in one place without a central list of every id:
 * a surface adds `SECTION_BAND.state + 2` and lands where it belongs.
 *
 * The order is the question an operator asks, in the order they ask it:
 * what is it doing → what is it → what is it pretending to be → what can I do
 * to it → what is on it → the rarely-touched settings.
 */
export const SECTION_BAND = {
  /** Live boot progress. Always first, always open. */
  now: 100,
  /** What the device IS: name, hardware, disk, image. */
  identity: 200,
  /** What it is simulating: battery, radio, sensors, position. */
  state: 300,
  /** What can be done to it: checkpoints, instances, clone, capture. */
  ops: 400,
  /** What is on it: packages, files, logs, a shell. */
  contents: 500,
  /** Rarely touched: locale, ports, traffic, properties. */
  advanced: 600,
} as const;

/* -------------------------------------------------------------------------
 * Status items — compact readouts in the phone status bar
 * ---------------------------------------------------------------------- */

export interface StatusItemEntry extends RegistryEntry {
  /** An icon-sized mark, 32px at most. Render nothing when idle. */
  render: () => React.ReactNode;
}

export const statusItems = createRegistry<StatusItemEntry>();

/* -------------------------------------------------------------------------
 * Screens — anything that can be pushed onto a tab's stack
 * ---------------------------------------------------------------------- */

export interface ScreenEntry extends RegistryEntry {
  /** The title the stack header shows. */
  title: (params: RouteParams) => string;
  render: (params: RouteParams) => React.ReactNode;
}

/** Register a pushable screen. Routes name a screen by its id. */
export const screens = createRegistry<ScreenEntry>();

/* -------------------------------------------------------------------------
 * Navigation — five tabs, one stack per tab
 * ---------------------------------------------------------------------- */

/** The bottom bar. Order here is the order on screen. */
export const TABS = [
  "fleet",
  "images",
  "create",
  "connect",
  "settings",
] as const;
export type TabId = (typeof TABS)[number];

export type RouteParams = Record<string, string>;

export interface Route {
  /** Unique per push, so the same screen can sit twice on one stack. */
  key: string;
  /** A `screens` id. The root of every stack is the tab's own pane. */
  screen: string;
  params: RouteParams;
}

/** What the last navigation did, so the stack can pick its animation. */
export interface NavEvent {
  kind: "push" | "pop" | "tab" | "none";
  /** Increments on every navigation. */
  serial: number;
  /** For a tab switch: -1 when the new tab sits to the left, 1 to the right. */
  dir?: -1 | 1;
  /** A keyboard switch: no motion, as for any shortcut. */
  instant?: boolean;
}

/** The pane id a legacy `setPane` call names, resolved to a tab. */
const PANE_TAB: Record<string, TabId> = {
  fleet: "fleet",
  images: "images",
  create: "create",
  connect: "connect",
  settings: "settings",
};

let routeSerial = 0;
function route(screen: string, params: RouteParams = {}): Route {
  routeSerial += 1;
  return { key: `${screen}:${routeSerial}`, screen, params };
}

/* -------------------------------------------------------------------------
 * Shell state
 * ---------------------------------------------------------------------- */

/**
 * Navigation, selection and the palette. The device list is not here: read it
 * with the selectors in `@/hooks/use-devices`, so a status event renders only
 * the components that show that device.
 */
export interface ShellValue {
  /** Reload the fleet after a user action. Stable. */
  refresh: () => Promise<void>;
  sdk: SdkStatus | null;
  /** Re-read the SDK status, after a setup or an install. */
  refreshSdk: () => Promise<void>;

  /** The device the device screen and every device-scoped command act on. */
  selectedId: string | null;
  /** Every selected device, focused one last. Batch commands use this. */
  selectedIds: string[];
  /** Replace the selection, or toggle one device with `{ additive: true }`. */
  select: (id: string | null, options?: { additive?: boolean }) => void;
  /** Replace the whole selection. The last id is the focused device. */
  setSelection: (ids: string[]) => void;

  /** The active tab. */
  tab: TabId;
  /** Switch tabs. `instant` (a keyboard shortcut) skips the motion. */
  setTab: (tab: TabId, options?: { instant?: boolean }) => void;
  /** Routes pushed on the active tab, root excluded. */
  stack: readonly Route[];
  /** Every tab's stack, so a hidden tab keeps its place. */
  stacks: Readonly<Record<TabId, readonly Route[]>>;
  push: (screen: string, params?: RouteParams) => void;
  pop: () => void;
  popToRoot: () => void;
  nav: NavEvent;
  /** Select a device and show its screen on the fleet tab. */
  openDevice: (id: string) => void;
  /** Go to a tab and show one screen on it, over the tab's root. */
  show: (tab: TabId, screen: string, params?: RouteParams) => void;

  /** Legacy pane id: the active tab, or the pushed pane. */
  pane: string;
  /** Switch to a tab by pane id, or push any other registered pane. */
  setPane: (id: string) => void;

  /** True while a device screen is on top. Kept for registered commands. */
  inspectorOpen: boolean;
  setInspectorOpen: (open: boolean) => void;

  paletteOpen: boolean;
  /** Open the palette, optionally seeded with a query. */
  openPalette: (query?: string) => void;
  closePalette: () => void;
  /** The seed query for the next open. Read once by the palette. */
  paletteSeed: string;
}

const ShellContext = createContext<ShellValue | null>(null);

export function useShell(): ShellValue {
  const value = useContext(ShellContext);
  if (!value) {
    throw new Error("useShell must be used inside <AppShell>");
  }
  return value;
}

/** The focused device, or `null`. Renders again when that device changes. */
export function useSelectedDevice(): Device | null {
  return useDevice(useShell().selectedId);
}

export interface ShellProviderProps {
  sdk: SdkStatus | null;
  refreshSdk: () => Promise<void>;
  defaultPane: string;
  children: React.ReactNode;
}

type Stacks = Record<TabId, Route[]>;
const EMPTY_STACKS: Stacks = {
  fleet: [],
  images: [],
  create: [],
  connect: [],
  settings: [],
};

export function ShellProvider({
  sdk,
  refreshSdk,
  defaultPane,
  children,
}: ShellProviderProps) {
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [tab, setTabState] = useState<TabId>(PANE_TAB[defaultPane] ?? "fleet");
  const [stacks, setStacks] = useState<Stacks>(EMPTY_STACKS);
  const [nav, setNav] = useState<NavEvent>({ kind: "none", serial: 0 });
  const [paletteOpen, setPaletteOpen] = useState(false);
  const seed = useRef("");
  // Read by callbacks that must not re-create on every navigation.
  const tabRef = useRef(tab);
  tabRef.current = tab;
  // Where Create returns to when its button is pressed again.
  const beforeCreate = useRef<TabId>("fleet");

  const mark = useCallback(
    (kind: NavEvent["kind"], extra: Pick<NavEvent, "dir" | "instant"> = {}) => {
      setNav((prev) => ({ kind, serial: prev.serial + 1, ...extra }));
    },
    [],
  );

  const select = useCallback(
    (id: string | null, options?: { additive?: boolean }) => {
      setSelectedIds((prev) => {
        if (id === null) return [];
        if (!options?.additive) return [id];
        const without = prev.filter((value) => value !== id);
        // Toggling off the focused device keeps the rest of the selection.
        if (without.length !== prev.length) return without;
        return [...without, id];
      });
    },
    [],
  );

  const setSelection = useCallback((ids: string[]) => {
    setSelectedIds([...new Set(ids)]);
  }, []);

  const setTab = useCallback(
    (next: TabId, options: { instant?: boolean } = {}) => {
      const toward = (target: TabId): NavEvent["dir"] =>
        TABS.indexOf(target) < TABS.indexOf(tabRef.current) ? -1 : 1;
      if (next === "create" && tabRef.current === "create") {
        // Create is a place you visit: its button closes it again.
        const back = beforeCreate.current;
        setTabState(back);
        mark("tab", { dir: toward(back), instant: options.instant });
        return;
      }
      if (next === "create") beforeCreate.current = tabRef.current;
      if (next === tabRef.current) {
        // A second tap on the active tab returns to its root, as on a phone.
        setStacks((prev) =>
          prev[next].length === 0 ? prev : { ...prev, [next]: [] },
        );
        mark("pop");
        return;
      }
      setTabState(next);
      mark("tab", { dir: toward(next), instant: options.instant });
    },
    [mark],
  );

  const pushOn = useCallback(
    (target: TabId, screen: string, params: RouteParams = {}) => {
      setStacks((prev) => {
        const top = prev[target].at(-1);
        // Pushing the screen that is already on top is a no-op, not a copy.
        if (
          top &&
          top.screen === screen &&
          JSON.stringify(top.params) === JSON.stringify(params)
        ) {
          return prev;
        }
        return { ...prev, [target]: [...prev[target], route(screen, params)] };
      });
    },
    [],
  );

  const push = useCallback(
    (screen: string, params: RouteParams = {}) => {
      pushOn(tabRef.current, screen, params);
      mark("push");
    },
    [pushOn, mark],
  );

  const pop = useCallback(() => {
    setStacks((prev) => {
      const current = prev[tabRef.current];
      if (current.length === 0) return prev;
      return { ...prev, [tabRef.current]: current.slice(0, -1) };
    });
    mark("pop");
  }, [mark]);

  const popToRoot = useCallback(() => {
    setStacks((prev) => ({ ...prev, [tabRef.current]: [] }));
    mark("pop");
  }, [mark]);

  const show = useCallback(
    (target: TabId, screen: string, params: RouteParams = {}) => {
      const switching = tabRef.current !== target;
      if (switching && target === "create") {
        beforeCreate.current = tabRef.current;
      }
      setTabState(target);
      setStacks((prev) => ({ ...prev, [target]: [route(screen, params)] }));
      mark(switching ? "tab" : "push");
    },
    [mark],
  );

  const openDevice = useCallback(
    (id: string) => {
      select(id);
      show("fleet", "device", { id });
    },
    [select, show],
  );

  const setPane = useCallback(
    (id: string) => {
      const target = PANE_TAB[id];
      if (target) {
        setStacks((prev) =>
          prev[target].length === 0 ? prev : { ...prev, [target]: [] },
        );
        if (target !== tabRef.current) {
          if (target === "create") beforeCreate.current = tabRef.current;
          setTabState(target);
          mark("tab");
        } else {
          mark("pop");
        }
        return;
      }
      push("pane", { pane: id });
    },
    [push, mark],
  );

  // A deleted device leaves the selection. Only a change of membership
  // renders the provider, not a change of status.
  const idsKey = useDeviceIdsKey();
  const liveSelection = useMemo(() => {
    const known = new Set(idsKey.split("\n"));
    const live = selectedIds.filter((id) => known.has(id));
    return live.length === selectedIds.length ? selectedIds : live;
  }, [selectedIds, idsKey]);
  const selectedId = liveSelection.at(-1) ?? null;

  const stack = stacks[tab];
  const top = stack.at(-1);
  const inspectorOpen = top?.screen === "device";
  const pane = top?.screen === "pane" ? (top.params.pane ?? tab) : tab;

  const setInspectorOpen = useCallback(
    (open: boolean) => {
      if (open && selectedId) openDevice(selectedId);
      if (!open && inspectorOpen) pop();
    },
    [selectedId, openDevice, inspectorOpen, pop],
  );

  const openPalette = useCallback((query = "") => {
    seed.current = query;
    setPaletteOpen(true);
  }, []);
  const closePalette = useCallback(() => setPaletteOpen(false), []);

  const value = useMemo<ShellValue>(
    () => ({
      refresh: refreshFleet,
      sdk,
      refreshSdk,
      selectedId,
      selectedIds: liveSelection,
      select,
      setSelection,
      tab,
      setTab,
      stack,
      stacks,
      push,
      pop,
      popToRoot,
      nav,
      openDevice,
      show,
      pane,
      setPane,
      inspectorOpen,
      setInspectorOpen,
      paletteOpen,
      openPalette,
      closePalette,
      paletteSeed: seed.current,
    }),
    [
      sdk,
      refreshSdk,
      selectedId,
      liveSelection,
      select,
      setSelection,
      tab,
      setTab,
      stack,
      stacks,
      push,
      pop,
      popToRoot,
      nav,
      openDevice,
      show,
      pane,
      setPane,
      inspectorOpen,
      setInspectorOpen,
      paletteOpen,
      openPalette,
      closePalette,
    ],
  );

  return (
    <ShellContext.Provider value={value}>{children}</ShellContext.Provider>
  );
}
