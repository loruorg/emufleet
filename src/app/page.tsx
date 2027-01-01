"use client";

import { AppShell } from "@/components/shell/app-shell";
import { Surfaces } from "@/components/surfaces";

/**
 * The whole app is one shell in a phone's grammar: tabs, one stack of screens
 * each, and search over all of it.
 */
export default function Home() {
  return (
    <>
      <AppShell defaultPane="apps" />
      {/* After the shell: a surface that replaces one of the shell's own
        panes needs its registration effect to run last. */}
      <Surfaces />
    </>
  );
}
