"use client";

import { DevGate } from "@/components/dev-gate";
import { I18nProvider } from "@/components/i18n-provider";
import { MotionProvider } from "@/components/motion/motion-provider";
import { ThemeProvider } from "@/components/theme-provider";
import { Toaster } from "@/components/ui/sonner";

export function ClientProviders({ children }: { children: React.ReactNode }) {
  return (
    <I18nProvider>
      <ThemeProvider>
        <MotionProvider>
          <DevGate>{children}</DevGate>
          <Toaster />
        </MotionProvider>
      </ThemeProvider>
    </I18nProvider>
  );
}
