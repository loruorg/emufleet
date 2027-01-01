import type { Metadata, Viewport } from "next";

import { tabular, technor } from "@/app/fonts";
import { ClientProviders } from "@/components/client-providers";
import "@/styles/globals.css";
import "@/styles/motion.css";
import "@/styles/control-motion.css";
import "@/styles/phone.css";
import "@/styles/compat.css";
import "@/styles/phones.css";
import "@/styles/create.css";
import "@/styles/primitives.css";
import "@/styles/settings.css";
import "@/styles/library.css";
import "@/styles/sections.css";
import "@/styles/routes.css";
import "@/styles/onboarding.css";
import "@/styles/extras.css";
import "@/styles/device-window.css";

export const metadata: Metadata = {
  title: "EmuFleet",
  description: "Self-contained cross-platform Android emulator fleet manager",
  icons: {
    icon: [
      { url: "/favicon.ico", sizes: "any" },
      { url: "/favicon.svg", type: "image/svg+xml", sizes: "any" },
    ],
  },
};

export const viewport: Viewport = {
  // The window is dark by default because the scene is: a developer at a desk
  // watching a fleet boot, often for hours.
  // Both values are `--ground` for their theme. Keep them in step with
  // `globals.css`, or the window chrome paints a seam against the app.
  themeColor: [
    { media: "(prefers-color-scheme: light)", color: "#f2f2f2" },
    { media: "(prefers-color-scheme: dark)", color: "#000000" },
  ],
};

export default function RootLayout({
  children,
}: Readonly<{
  children: React.ReactNode;
}>) {
  return (
    <html
      lang="en"
      suppressHydrationWarning
      className={`${technor.variable} ${tabular.variable}`}
    >
      <body>
        <ClientProviders>{children}</ClientProviders>
      </body>
    </html>
  );
}
