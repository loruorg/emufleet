"use client";

import { ThemeProvider as NextThemesProvider, useTheme } from "next-themes";
import type * as React from "react";

/**
 * Dark by default, so that the icons of the apps are the brightest thing in
 * the window.
 *
 * `disableTransitionOnChange` stays off so the ground and the ink cross-fade
 * between themes rather than snapping. The transition is declared once on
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
