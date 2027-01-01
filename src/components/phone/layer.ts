"use client";

import { createContext, useContext } from "react";

import { type TabId, useShell } from "@/components/shell/shell-context";

/** Where a screen sits in its tab's stack. Set by `TabStack`. */
export interface Layer {
  tab: TabId;
  /** 0 for the tab root. A screen with depth above 0 has a Back. */
  depth: number;
}

export const LayerContext = createContext<Layer>({ tab: "apps", depth: 0 });

/** The place of the screen this component is in. */
export function useLayer(): Layer {
  return useContext(LayerContext);
}

/**
 * True for the screen that the person sees. Screens below it and those of other
 * tabs stay mounted, and must not close or take files for the one on top.
 */
export function useIsOnTop(): boolean {
  const { tab, depth } = useLayer();
  const { tab: shown, stacks } = useShell();
  return tab === shown && stacks[tab].length === depth;
}
