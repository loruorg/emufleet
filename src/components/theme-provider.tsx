"use client";

import { ThemeProvider as NextThemesProvider, useTheme } from "next-themes";
import type * as React from "react";

/**
 * Dark by default, because the scene is: a developer or QA engineer at a desk,
 * watching between one and thirty emulators boot, often for hours.
 *
 * `disableTransitionOnChange` stays off so the ground and the ink cross-fade
 * between themes rather than snapping — the transition is declared once on
 * `body` in `globals.css`.
 */
export function ThemeProvider({
  children,
  ...props
}: React.ComponentProps<typeof NextThemesProvider>) {
  return (
    <NextThemesProvider
      attribute="class"
      defaultTheme="dark"
      enableSystem
      disableTransitionOnChange={false}
      {...props}
    >
      {children}
    </NextThemesProvider>
  );
}

export { useTheme };
