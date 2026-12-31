"use client";

import { useEffect } from "react";
import { useTranslation } from "react-i18next";

import { useDefaultCommands } from "@/components/command-palette/default-commands";
import { CommandPalette } from "@/components/command-palette/palette";
import { FirstRun } from "@/components/onboarding/first-run";
import { useLayerState } from "@/components/onboarding/store";
import { usePhoneScreens } from "@/components/phone/screens";
import { TabStack } from "@/components/phone/stack";
import { StatusBar } from "@/components/phone/status-bar";
import { TabBar } from "@/components/phone/tab-bar";
import { useBootSection } from "@/components/shell/boot-section";
import { ConfirmHost } from "@/components/shell/confirm";
import {
  ShellProvider,
  TABS,
  useShell,
} from "@/components/shell/shell-context";
import { UpdateNotice } from "@/components/updater/update-notice";
import { useShowDevice } from "@/components/windows/use-show-device";
import { usePlatformMark } from "@/hooks/use-platform-mark";
import type { SdkStatus } from "@/types/sdk";

export interface AppShellProps {
  sdk: SdkStatus | null;
  refreshSdk: () => Promise<void>;
  defaultPane: string;
}

/**
 * The whole interface, in a phone's grammar: a status bar on top, one stack of
 * screens per tab, a tab bar at the bottom, and search over all of it. There
 * is no sidebar. Every tab keeps its stack while another is showing.
 */
export function AppShell(props: AppShellProps) {
  return (
    <ShellProvider {...props}>
      <PhoneFrame />
    </ShellProvider>
  );
}

/** The frame's own registrations. A surface can replace any of them by id. */
function ShellDefaults() {
  const { t } = useTranslation();
  usePhoneScreens();
  useDefaultCommands(t);
  useBootSection(t);
  return null;
}

function PhoneFrame() {
  const { tab, setTab, pop, stack, openPalette, closePalette, paletteOpen } =
    useShell();
  const visited = useVisited(tab);
  const firstRun = useLayerState().opened;

  usePlatformMark();
  useShowDevice();

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const mod = event.metaKey || event.ctrlKey;
      const key = event.key.toLowerCase();
      if (mod && key === "k") {
        event.preventDefault();
        if (paletteOpen) closePalette();
        else openPalette();
        return;
      }
      if (paletteOpen) return;
      // A control that used the key already (an open Select closing, the
      // device screen sending Android Back) keeps it.
      if (event.defaultPrevented) return;
      if (mod && /^[1-5]$/.test(key)) {
        event.preventDefault();
        setTab(TABS[Number(key) - 1], { instant: true });
        return;
      }
      const typing = isTyping(event.target);
      const back =
        (mod && key === "[") || (!typing && key === "escape" && !mod);
      if (back && stack.length > 0 && !overlayOpen()) {
        event.preventDefault();
        pop();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [openPalette, closePalette, paletteOpen, setTab, pop, stack.length]);

  return (
    <div className="bg-ground text-ink flex h-dvh w-full flex-col overflow-hidden">
      <ShellDefaults />
      <StatusBar />
      <main className="relative mx-auto min-h-0 w-full max-w-[34rem] flex-1 overflow-hidden">
        <div className="contents" inert={firstRun}>
          {TABS.map((id) =>
            visited.has(id) ? (
              <TabStack key={id} tab={id} active={id === tab} />
            ) : null,
          )}
          <TabBar />
        </div>
        <FirstRun />
      </main>
      <CommandPalette />
      <ConfirmHost />
      <UpdateNotice />
    </div>
  );
}

const seen = new Set<string>();
/** Tabs mount on first visit and then stay, so each keeps its place. */
function useVisited(tab: string): ReadonlySet<string> {
  seen.add(tab);
  return seen;
}

/** A dialog, menu or list box is open over the screen and owns Escape. */
function overlayOpen(): boolean {
  return (
    document.querySelector(
      "[role=dialog], [role=alertdialog], [role=listbox], [role=menu]",
    ) !== null
  );
}

function isTyping(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return (
    target.isContentEditable ||
    target.tagName === "INPUT" ||
    target.tagName === "TEXTAREA" ||
    target.tagName === "SELECT"
  );
}
