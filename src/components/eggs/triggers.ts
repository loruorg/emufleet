"use client";

import type { TFunction } from "i18next";
import { useEffect } from "react";
import { toast } from "sonner";

import { dessertFor, normaliseQuery } from "@/components/eggs/catalog";
import {
  KeySequence,
  KONAMI,
  RepeatPress,
  ShakeDetector,
} from "@/components/eggs/detectors";
import { eggPlaying, playEgg } from "@/components/eggs/player";

/**
 * The listeners that find eggs. Each one only watches: it never prevents a
 * default, stops an event, or changes what the input does in the app.
 */

function isTyping(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return (
    target.isContentEditable ||
    target.tagName === "INPUT" ||
    target.tagName === "TEXTAREA" ||
    target.tagName === "SELECT"
  );
}

const MODIFIERS = new Set(["Shift", "Control", "Alt", "Meta", "CapsLock"]);

/** The Konami code anywhere, and Shift+G three times outside a text field. */
export function useKeyTriggers(): void {
  useEffect(() => {
    const konami = new KeySequence(KONAMI);
    const shiftG = new RepeatPress(3, 1200);
    const onKey = (event: KeyboardEvent) => {
      if (eggPlaying() || event.repeat || MODIFIERS.has(event.key)) return;
      const now = event.timeStamp || performance.now();
      if (!event.metaKey && !event.ctrlKey && !event.altKey) {
        if (konami.push(event.key, now)) {
          playEgg("konami");
          return;
        }
      }
      const plainG =
        event.key === "G" &&
        event.shiftKey &&
        !event.metaKey &&
        !event.ctrlKey &&
        !event.altKey;
      if (!plainG || isTyping(event.target)) {
        shiftG.reset();
        return;
      }
      if (shiftG.push(now)) playEgg("gravity");
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);
}

/** How long a search query must rest before it counts as asked. */
const SETTLE_MS = 600;

/**
 * A search field whose whole query is a dessert name plays that dessert;
 * `adb shell` typed into the command palette plays the rain. The search
 * itself runs as normal.
 */
export function useSearchTriggers(): void {
  useEffect(() => {
    const fired = new WeakMap<HTMLInputElement, string>();
    let timer = 0;
    const onInput = (event: Event) => {
      const field = event.target;
      if (!(field instanceof HTMLInputElement)) return;
      const search =
        field.type === "search" || field.getAttribute("role") === "combobox";
      if (!search) return;
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        if (!field.isConnected || document.activeElement !== field) return;
        const query = normaliseQuery(field.value);
        if (fired.get(field) === query) return;
        const palette = field.closest('[data-slot="palette"]') !== null;
        const egg =
          palette && query === "adb shell" ? "matrix" : dessertFor(query);
        if (!egg) {
          fired.delete(field);
          return;
        }
        fired.set(field, query);
        playEgg(egg);
      }, SETTLE_MS);
    };
    document.addEventListener("input", onInput, true);
    return () => {
      window.clearTimeout(timer);
      document.removeEventListener("input", onInput, true);
    };
  }, []);
}

/**
 * Shaking the window. A drag on the title bar is watched as pointer moves; a
 * native window drag is watched through the window's moved events, because
 * the page sees no pointer moves while the system moves the window.
 */
export function useShakeTrigger(): void {
  useEffect(() => {
    const shake = new ShakeDetector();
    let dragging = false;
    const onDown = (event: PointerEvent) => {
      const target = event.target;
      dragging =
        target instanceof Element &&
        target.closest("[data-tauri-drag-region]") !== null;
      shake.reset();
    };
    const onMove = (event: PointerEvent) => {
      if (!dragging || eggPlaying()) return;
      if (shake.push(event.screenX, event.screenY, event.timeStamp)) {
        dragging = false;
        playEgg("gravity");
      }
    };
    const onUp = () => {
      dragging = false;
    };
    window.addEventListener("pointerdown", onDown, true);
    window.addEventListener("pointermove", onMove, true);
    window.addEventListener("pointerup", onUp, true);
    window.addEventListener("pointercancel", onUp, true);

    let unlisten: (() => void) | null = null;
    let live = true;
    if ("__TAURI_INTERNALS__" in window) {
      const moved = new ShakeDetector();
      void import("@tauri-apps/api/window")
        .then(({ getCurrentWindow }) =>
          getCurrentWindow().onMoved(({ payload }) => {
            if (eggPlaying()) return;
            const ratio = window.devicePixelRatio || 1;
            const now = performance.now();
            if (moved.push(payload.x / ratio, payload.y / ratio, now)) {
              playEgg("gravity");
            }
          }),
        )
        .then((stop) => {
          if (live) unlisten = stop;
          else stop();
        })
        .catch(() => {});
    }
    return () => {
      live = false;
      unlisten?.();
      window.removeEventListener("pointerdown", onDown, true);
      window.removeEventListener("pointermove", onMove, true);
      window.removeEventListener("pointerup", onUp, true);
      window.removeEventListener("pointercancel", onUp, true);
    };
  }, []);
}

const TAPS = 7;
const COUNTDOWN_FROM = 4;
/** A pause this long between taps starts the count again. */
const TAP_GAP_MS = 3000;
const TOAST_ID = "egg-build";

/**
 * Seven taps on the app version in Settings > About. From the fourth tap a
 * toast counts down, the way a phone unlocks its developer options.
 */
export function useVersionTaps(t: TFunction): void {
  useEffect(() => {
    let taps = 0;
    let last = 0;
    const onClick = (event: MouseEvent) => {
      const target = event.target;
      if (!(target instanceof Element) || eggPlaying()) return;
      const row = target.closest(".group-row");
      if (!row?.querySelector('[data-egg="version"]')) return;
      const now = performance.now();
      taps = now - last > TAP_GAP_MS ? 1 : taps + 1;
      last = now;
      if (taps >= TAPS) {
        taps = 0;
        toast.dismiss(TOAST_ID);
        playEgg("build");
        return;
      }
      if (taps >= COUNTDOWN_FROM) {
        toast(t("eggs.countdown", { count: TAPS - taps }), {
          id: TOAST_ID,
          duration: TAP_GAP_MS,
        });
      }
    };
    document.addEventListener("click", onClick);
    return () => document.removeEventListener("click", onClick);
  }, [t]);
}
