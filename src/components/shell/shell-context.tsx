"use client";

import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  createRegistry,
  type RegistryEntry,
} from "@/components/shell/registry";

/* -------------------------------------------------------------------------
 * Panes: the root of each tab
 * ---------------------------------------------------------------------- */

export interface PaneEntry extends RegistryEntry {
  /** Draws its own `<Screen>`. Kept mounted once first shown. */
  render: () => React.ReactNode;
}

/** Register the root of a tab, with the id of the tab. */
export const panes = createRegistry<PaneEntry>();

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
  "apps",
  "phones",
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

let routeSerial = 0;
function route(screen: string, params: RouteParams = {}): Route {
  routeSerial += 1;
  return { key: `${screen}:${routeSerial}`, screen, params };
}

/* -------------------------------------------------------------------------
 * Shell state
 * ---------------------------------------------------------------------- */

/** Navigation and the palette. */
export interface ShellValue {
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
  /** Go to a tab and show one screen on it, over the tab's root. */
  show: (tab: TabId, screen: string, params?: RouteParams) => void;

  /** Go to the root of a tab. */
  setPane: (id: TabId) => void;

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

export interface ShellProviderProps {
  defaultPane: TabId;
  children: React.ReactNode;
}

type Stacks = Record<TabId, Route[]>;
const EMPTY_STACKS: Stacks = {
  apps: [],
  phones: [],
  create: [],
  connect: [],
  settings: [],
};

export function ShellProvider({ defaultPane, children }: ShellProviderProps) {
  const [tab, setTabState] = useState<TabId>(defaultPane);
  const [stacks, setStacks] = useState<Stacks>(EMPTY_STACKS);
  const [nav, setNav] = useState<NavEvent>({ kind: "none", serial: 0 });
  const [paletteOpen, setPaletteOpen] = useState(false);
  const seed = useRef("");
  // Read by callbacks that must not re-create on every navigation.
  const tabRef = useRef(tab);
  tabRef.current = tab;
  // Where Create returns to when its button is pressed again.
  const beforeCreate = useRef<TabId>("apps");

  const mark = useCallback(
    (kind: NavEvent["kind"], extra: Pick<NavEvent, "dir" | "instant"> = {}) => {
      setNav((prev) => ({ kind, serial: prev.serial + 1, ...extra }));
    },
    [],
  );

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

  const setPane = useCallback(
    (target: TabId) => {
      setStacks((prev) =>
        prev[target].length === 0 ? prev : { ...prev, [target]: [] },
      );
      if (target === tabRef.current) {
        mark("pop");
        return;
      }
      if (target === "create") beforeCreate.current = tabRef.current;
      setTabState(target);
      mark("tab");
    },
    [mark],
  );

  const stack = stacks[tab];

  const openPalette = useCallback((query = "") => {
    seed.current = query;
    setPaletteOpen(true);
  }, []);
  const closePalette = useCallback(() => setPaletteOpen(false), []);

  const value = useMemo<ShellValue>(
    () => ({
      tab,
      setTab,
      stack,
      stacks,
      push,
      pop,
      popToRoot,
      nav,
      show,
      setPane,
      paletteOpen,
      openPalette,
      closePalette,
      paletteSeed: seed.current,
    }),
    [
      tab,
      setTab,
      stack,
      stacks,
      push,
      pop,
      popToRoot,
      nav,
      show,
      setPane,
      paletteOpen,
      openPalette,
      closePalette,
    ],
  );

  return (
    <ShellContext.Provider value={value}>{children}</ShellContext.Provider>
  );
}
