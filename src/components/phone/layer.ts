"use client";

import { createContext, useContext } from "react";

/** Where a screen sits in its tab's stack. Set by `TabStack`. */
export interface Layer {
  /** 0 for the tab root. A screen with depth above 0 has a Back. */
  depth: number;
}

export const LayerContext = createContext<Layer>({ depth: 0 });

/** The depth of the screen this component is in. */
export function useLayer(): Layer {
  return useContext(LayerContext);
}
