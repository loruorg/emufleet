"use client";

import { useEffect, useRef, useState } from "react";

import {
  AppsSetup,
  useOpenAfterSetup,
} from "@/components/onboarding/apps-setup";
import {
  EmulatorSetup,
  useEmulatorReadyToast,
} from "@/components/onboarding/emulator-setup";
import {
  openSetup,
  type SetupSubject,
  useLayerState,
} from "@/components/onboarding/store";
import { useSetupRun } from "@/components/phone/setup-run";
import { useShell } from "@/components/shell/shell-context";
import { useCompatStatus } from "@/hooks/use-compat";
import { useMotionReduced } from "@/hooks/use-motion-preference";

const LEAVE_MS = 260;

/**
 * First run, over the whole window. It opens by itself on a computer where
 * neither apps nor emulators are ready, and sets up apps. A computer that
 * already has emulators goes straight to its tabs.
 */
export function FirstRun() {
  const { sdk } = useShell();
  const apps = useCompatStatus();
  const layer = useLayerState();
  const run = useSetupRun();

  const first: SetupSubject | null =
    !sdk || !apps || sdk.ready || apps.ready
      ? null
      : apps.supported
        ? "apps"
        : "emulator";
  const autoOpened = useRef(false);
  useEffect(() => {
    if (first && !layer.opened && !layer.hidden) {
      autoOpened.current = true;
      openSetup({ for: first });
    }
  }, [first, layer.opened, layer.hidden]);

  useEmulatorReadyToast(run, layer.opened && layer.subject === "emulator");
  useOpenAfterSetup();

  const [mounted, setMounted] = useState(layer.opened);
  const box = useRef<HTMLDivElement>(null);
  const reduced = useMotionReduced();
  // A layer that leaves keeps the picture it had.
  const subject = useRef(layer.subject);
  if (layer.opened) subject.current = layer.subject;
  if (layer.opened && !mounted) setMounted(true);

  // Arrive from below; leave downwards into the tabs.
  useEffect(() => {
    const element = box.current;
    if (!element || reduced) {
      if (!layer.opened) setMounted(false);
      return;
    }
    if (layer.opened) {
      element.animate(
        [{ transform: "translate3d(0, 1.5rem, 0)" }, { transform: "none" }],
        { duration: 360, easing: "cubic-bezier(0.16, 1, 0.3, 1)" },
      );
      return;
    }
    const leave = element.animate(
      [{ transform: "none" }, { transform: "translate3d(0, 100%, 0)" }],
      {
        duration: LEAVE_MS,
        easing: "cubic-bezier(0.55, 0, 1, 0.45)",
        fill: "forwards",
      },
    );
    const done = () => setMounted(false);
    leave.finished.then(done, done);
  }, [layer.opened, reduced]);

  // Focus follows the layer: into its action when it opens, back to the
  // screen under it when it goes.
  useEffect(() => {
    if (layer.opened) {
      // Opened at launch: leave focus where the platform puts it.
      if (autoOpened.current) {
        autoOpened.current = false;
        return;
      }
      const id = requestAnimationFrame(() =>
        box.current
          ?.querySelector<HTMLElement>(".first-run-dock button:not(:disabled)")
          ?.focus({ preventScroll: true }),
      );
      return () => cancelAnimationFrame(id);
    }
    const focused = document.activeElement;
    if (focused && focused !== document.body && !box.current?.contains(focused))
      return;
    document
      .querySelector<HTMLElement>(
        '.tab-root[data-active="true"] .stack-layer:last-child [data-screen-title]',
      )
      ?.focus({ preventScroll: true });
  }, [layer.opened]);

  if (!mounted) return null;
  return (
    <div
      ref={box}
      className="first-run absolute inset-0 z-40 flex flex-col"
      inert={!layer.opened}
    >
      <div
        aria-hidden="true"
        className="first-run-ground bg-ground absolute inset-0"
      />
      {subject.current === "apps" ? <AppsSetup /> : <EmulatorSetup />}
    </div>
  );
}
