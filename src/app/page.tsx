"use client";

import { AppShell } from "@/components/shell/app-shell";
import { Surfaces } from "@/components/surfaces";
import { useFleetSync } from "@/hooks/use-devices";
import { useSdkStatus } from "@/hooks/use-sdk-status";

/**
 * The whole app is one shell in a phone's grammar: five tabs, one stack of
 * screens each, and search over all of it.
 */
export default function Home() {
  const { status: sdk, refresh: refreshSdk } = useSdkStatus();
  useFleetSync();

  return (
    <>
      <AppShell sdk={sdk} refreshSdk={refreshSdk} defaultPane="fleet" />
      {/* After the shell: a surface that replaces one of the shell's own
        panes needs its registration effect to run last. The device and
        fleet windows mount no surfaces. */}
      <Surfaces />
    </>
  );
}
