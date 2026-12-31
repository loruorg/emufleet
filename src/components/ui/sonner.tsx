"use client";

import { usePathname } from "next/navigation";
import { Toaster as Sonner, type ToasterProps } from "sonner";

import { useTheme } from "@/components/theme-provider";

/** Over the 68px tab bar, with a 12px gap. */
const BOTTOM = 80;
const SIDE = 12;
/** In a device window: over the screen, left of the strip of buttons. */
const DEVICE_WINDOW = { bottom: 16, left: 16, right: 72 };

/**
 * Toasts rise from the bottom, over the tab bar, as rounded slabs on the
 * floating surface. Black and white only. At the top they covered Back and
 * the header actions; at the bottom they cover only the end of a scroll body,
 * which scrolls clear of them.
 *
 * Every one of Sonner's five tone slots is pinned to a token here, including
 * the ones this app does not raise itself. Sonner falls back to its own green
 * and amber for any slot left unset, and its type icons are drawn in the slot's
 * text colour, so a single missing line is enough to put the only hue in the
 * product on top of everything else. What separates a success from a failure
 * here is the icon Sonner already draws plus a step along the ramp, not colour.
 *
 * The window is phone-sized, so Sonner's own mobile layout (under 600px) is
 * the one that shows: full width minus the side margins.
 */
const Toaster = ({ ...props }: ToasterProps) => {
  const { resolvedTheme = "dark" } = useTheme();
  const offset = usePathname().startsWith("/device")
    ? DEVICE_WINDOW
    : { bottom: BOTTOM, left: SIDE, right: SIDE };

  return (
    <Sonner
      theme={resolvedTheme as ToasterProps["theme"]}
      position="bottom-center"
      offset={offset}
      mobileOffset={offset}
      gap={8}
      visibleToasts={3}
      swipeDirections={["bottom", "left", "right"]}
      // Not `group`: phone.css owns that class for grouped lists, and its
      // `overflow: clip` on this zero-height list would hide every toast.
      className="toaster"
      style={
        {
          "--normal-bg": "var(--float)",
          "--normal-text": "var(--ink)",
          "--normal-border": "transparent",
          "--success-bg": "var(--float)",
          "--success-text": "var(--running-ink)",
          "--success-border": "transparent",
          "--error-bg": "var(--float)",
          "--error-text": "var(--error-ink)",
          "--error-border": "transparent",
          "--warning-bg": "var(--float)",
          "--warning-text": "var(--booting-ink)",
          "--warning-border": "transparent",
          "--info-bg": "var(--float)",
          "--info-text": "var(--muted)",
          "--info-border": "transparent",
          "--border-radius": "20px",
          "--width": "min(400px, calc(100vw - 24px))",
          zIndex: 99999,
        } as React.CSSProperties
      }
      toastOptions={{
        className: "ef-toast",
        style: { pointerEvents: "auto" },
      }}
      {...props}
    />
  );
};

export { Toaster };
