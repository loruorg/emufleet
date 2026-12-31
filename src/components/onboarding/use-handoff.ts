"use client";

import { useEffect, useRef, useState } from "react";

import { closeSetup, useLayerState } from "@/components/onboarding/store";
import type { SetupRun } from "@/components/phone/setup-run";
import { useShell } from "@/components/shell/shell-context";
import { useMotionReduced } from "@/hooks/use-motion-preference";

const MOVE_MS = 620;
const PUSH_EASE = "cubic-bezier(0.32, 0.72, 0, 1)";
const EASE_IN = "cubic-bezier(0.55, 0, 1, 0.45)";
const EASE_OUT = "cubic-bezier(0.16, 1, 0.3, 1)";

const frame = () =>
  new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));

/**
 * The end of setup. The new device's screen opens under the layer; once it
 * has settled, the frame on the layer moves and scales onto that screen's
 * frame while the rest of the layer clears, then the layer goes and the
 * device's own glass, booting, is in its place. With reduced motion the
 * screen simply replaces the layer.
 *
 * Returns true while the frame moves.
 */
export function useHandoff(
  run: SetupRun,
  glass: React.RefObject<HTMLDivElement | null>,
  content: React.RefObject<HTMLDivElement | null>,
): boolean {
  const { openDevice, refresh, refreshSdk } = useShell();
  const { opened } = useLayerState();
  const reduced = useMotionReduced();
  const [moving, setMoving] = useState(false);
  const handled = useRef<string | null>(null);
  const id = run.summary?.created_device_id ?? null;
  const ended = run.phase === "ended" && run.end === "ready";

  useEffect(() => {
    if (!ended || !opened) return;
    const key = id ?? "none";
    if (handled.current === key) return;
    handled.current = key;
    if (!id) {
      // Another program ran this setup, such as the command line, so the
      // window has not read yet what is there now. Until it has, the first
      // run would open again.
      void Promise.all([refreshSdk(), refresh()]).finally(closeSetup);
      return;
    }
    openDevice(id);
    if (reduced) {
      closeSetup();
      return;
    }
    setMoving(true);
    void fly(id, glass.current, content.current).finally(() => {
      setMoving(false);
      closeSetup();
    });
  }, [
    ended,
    opened,
    id,
    openDevice,
    refresh,
    refreshSdk,
    reduced,
    glass,
    content,
  ]);

  return moving;
}

/**
 * Wait for the element's finite animations; loops never finish. A paused
 * animation would hold forever, so the wait has a ceiling.
 */
async function settled(element: Element | null) {
  if (!element) return;
  const ceiling = new Promise((resolve) => setTimeout(resolve, 1200));
  const all = Promise.all(
    element
      .getAnimations({ subtree: true })
      .filter(
        (animation) =>
          animation.effect?.getComputedTiming().endTime !==
          Number.POSITIVE_INFINITY,
      )
      .map((animation) => animation.finished.catch(() => undefined)),
  );
  await Promise.race([all, ceiling]);
}

async function fly(
  id: string,
  glass: HTMLDivElement | null,
  content: HTMLDivElement | null,
) {
  await frame();
  await frame();
  const target = document.querySelector<HTMLElement>(
    `[data-device-frame="${CSS.escape(id)}"]`,
  );
  const layer = glass?.closest<HTMLElement>(".first-run");
  if (!target || !glass || !layer) return;
  // The push and the frame's own arrival finish under the layer first.
  await settled(target.closest(".stack-layer"));

  if (content) content.style.overflow = "visible";
  const from = glass.getBoundingClientRect();
  const to = target.getBoundingClientRect();
  if (from.width === 0 || to.width === 0) return;
  const dx = to.left + to.width / 2 - (from.left + from.width / 2);
  const dy = to.top + to.height / 2 - (from.top + from.height / 2);
  const sx = to.width / from.width;
  const sy = to.height / from.height;

  for (const element of layer.querySelectorAll("[data-handoff-fade]")) {
    element.animate(
      [
        { opacity: 1, transform: "none" },
        { opacity: 0, transform: "translate3d(0, 1rem, 0)" },
      ],
      { duration: 220, easing: EASE_IN, fill: "forwards" },
    );
  }
  layer
    .querySelector(".first-run-ground")
    ?.animate([{ opacity: 1 }, { opacity: 0 }], {
      duration: 420,
      delay: 160,
      easing: EASE_OUT,
      fill: "forwards",
    });
  // The ink drains from the glass on the way, so it lands as dark glass,
  // the way the device's own screen looks while it boots.
  glass
    .querySelector(".glass-fill")
    ?.animate([{ transform: "scaleY(1)" }, { transform: "scaleY(0)" }], {
      duration: MOVE_MS,
      easing: EASE_OUT,
      fill: "forwards",
    });
  const move = glass.animate(
    [
      { transform: "none" },
      { transform: `translate3d(${dx}px, ${dy}px, 0) scale(${sx}, ${sy})` },
    ],
    { duration: MOVE_MS, easing: PUSH_EASE, fill: "forwards" },
  );
  await move.finished.catch(() => undefined);
  // Landed: the device's own frame is under it. Let it through.
  await glass
    .animate([{ opacity: 1 }, { opacity: 0 }], {
      duration: 140,
      easing: EASE_OUT,
      fill: "forwards",
    })
    .finished.catch(() => undefined);
}
