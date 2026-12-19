"use client";

import { invoke } from "@tauri-apps/api/core";
import {
  type RefObject,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";

import type { InputStep } from "@/components/canvas/input-queue";
import { useDrivenGroup } from "@/components/fleet/sync-store";
import { KeymapEngine } from "@/components/keymap/engine";
import { pressedButtons, stickVector } from "@/components/keymap/model";
import {
  toggleControls,
  useControlsOn,
  useEditing,
} from "@/components/keymap/store";
import { messageOf } from "@/hooks/use-fleet";
import { isMacPlatform } from "@/lib/format";
import { showErrorToast } from "@/lib/toast-utils";
import type { Foreground, KeymapProfile } from "@/types/keymap";

/** How often the foreground app is checked while controls are on. */
const FOREGROUND_MS = 3000;

/** The key, with ⌘ or Ctrl, that turns game controls on and off. */
export const TOGGLE_KEY = "g";

/** True for the toggle shortcut: ⌘G on macOS, Ctrl+G elsewhere. */
export function isToggle(event: {
  key: string;
  metaKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
}): boolean {
  const mod = isMacPlatform() ? event.metaKey : event.ctrlKey;
  return (
    mod && !event.altKey && !event.shiftKey && event.key.toLowerCase() === "g"
  );
}

/** True when this webview has the Gamepad API. */
export function gamepadsSupported(): boolean {
  return (
    typeof navigator !== "undefined" &&
    typeof navigator.getGamepads === "function"
  );
}

export interface Keymap {
  on: boolean;
  editing: boolean;
  /** The profile that matches the app in front, or `null`. */
  profile: KeymapProfile | null;
  /** True while the profile is in play: on, running, and not in the editor. */
  playing: boolean;
  /** The app in the foreground, when known. */
  package: string | null;
  aiming: boolean;
  /** Returns `true` when game controls used the key. */
  onKeyDown: (event: React.KeyboardEvent<HTMLElement>) => boolean;
  onKeyUp: (event: React.KeyboardEvent<HTMLElement>) => boolean;
  /** Returns `true` when aim mode used the click. */
  onPointerDown: (event: React.PointerEvent<HTMLElement>) => boolean;
  onPointerUp: (event: React.PointerEvent<HTMLElement>) => boolean;
  /** Lift every finger: the screen lost the keyboard. */
  onBlur: () => void;
  /** Read the foreground app again now, after a save. */
  refresh: () => void;
}

/**
 * Game controls for one device screen. Keys and gamepad go through the same
 * input queue as clicks (`push`), one finger per held contact.
 */
export function useKeymap(
  deviceId: string,
  armed: boolean,
  surface: RefObject<HTMLElement | null>,
  aspect: number,
  push: (step: InputStep) => void,
): Keymap {
  const { t } = useTranslation();
  const on = useControlsOn(deviceId);
  const editing = useEditing(deviceId);
  const group = useDrivenGroup(deviceId);
  const live = useRef({ aspect, group, push });
  live.current = { aspect, group, push };
  const [profile, setProfile] = useState<KeymapProfile | null>(null);
  const [pkg, setPkg] = useState<string | null>(null);
  const [aiming, setAiming] = useState(false);
  const [asks, setAsks] = useState(0);

  const engine = useRef<KeymapEngine | null>(null);
  if (engine.current === null) {
    engine.current = new KeymapEngine({
      send: (step) => live.current.push(step),
      aspect: () => live.current.aspect,
      sync: () => live.current.group !== null,
      onAim: setAiming,
    });
  }

  const playing = on && armed && !editing;
  const active = playing ? profile : null;
  useEffect(() => {
    engine.current?.setProfile(active);
  }, [active]);
  useEffect(() => () => engine.current?.releaseAll(), []);

  // Which app is in front, and its profile. Only while controls are on or
  // the editor is open.
  const watching = (on || editing) && armed;
  // biome-ignore lint/correctness/useExhaustiveDependencies: `asks` reads again after a save.
  useEffect(() => {
    if (!watching) {
      setProfile(null);
      setPkg(null);
      return;
    }
    let alive = true;
    let timer = 0;
    let warned = false;
    const step = async () => {
      try {
        const found = await invoke<Foreground | null>("keymap_foreground", {
          deviceId,
        });
        if (!alive) return;
        setPkg(found?.package ?? null);
        setProfile((before) =>
          sameProfile(before, found?.profile ?? null)
            ? before
            : (found?.profile ?? null),
        );
      } catch (error) {
        if (alive && !warned) {
          warned = true;
          showErrorToast(t("keymap.toast.foregroundFailed"), messageOf(error));
        }
      }
      if (alive) timer = window.setTimeout(step, FOREGROUND_MS);
    };
    void step();
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [deviceId, watching, asks, t]);

  // Aim: lock the pointer to the screen, read its movement, and leave aim
  // when the lock goes (Esc in the webview).
  useEffect(() => {
    const element = surface.current;
    if (!aiming || !element) return;
    let locked = false;
    const onMove = (event: MouseEvent) =>
      engine.current?.mouseMove(event.movementX, event.movementY);
    const onLock = () => {
      if (document.pointerLockElement === element) locked = true;
      else if (locked) engine.current?.setAim(false);
    };
    document.addEventListener("mousemove", onMove);
    document.addEventListener("pointerlockchange", onLock);
    try {
      const request = element.requestPointerLock?.() as unknown;
      if (request instanceof Promise) request.catch(() => undefined);
    } catch {
      /* No pointer lock here: aim reads the movement over the screen. */
    }
    return () => {
      document.removeEventListener("mousemove", onMove);
      document.removeEventListener("pointerlockchange", onLock);
      if (document.pointerLockElement === element) document.exitPointerLock();
    };
  }, [aiming, surface]);

  // The gamepad, read each frame while one is connected.
  useEffect(() => {
    if (!active || !gamepadsSupported()) return;
    let frame = 0;
    const read = () => {
      const pad = navigator.getGamepads().find((gamepad) => gamepad?.connected);
      if (pad) {
        engine.current?.pad(
          stickVector(pad.axes[0] ?? 0, pad.axes[1] ?? 0),
          stickVector(pad.axes[2] ?? 0, pad.axes[3] ?? 0),
          pressedButtons(pad.buttons),
        );
      }
      frame = window.requestAnimationFrame(read);
    };
    frame = window.requestAnimationFrame(read);
    return () => window.cancelAnimationFrame(frame);
  }, [active]);

  const onKeyDown = useCallback(
    (event: React.KeyboardEvent<HTMLElement>) => {
      if (isToggle(event)) {
        event.preventDefault();
        if (armed) toggleControls(deviceId);
        return true;
      }
      if (!engine.current?.active) return false;
      if (event.metaKey || event.ctrlKey) return false;
      // A repeat of a held key is used again, so it does not type on the
      // device either.
      const used = engine.current.keyDown(event.code);
      if (used) event.preventDefault();
      return used;
    },
    [armed, deviceId],
  );

  const onKeyUp = useCallback((event: React.KeyboardEvent<HTMLElement>) => {
    const used = engine.current?.keyUp(event.code) ?? false;
    if (used) event.preventDefault();
    return used;
  }, []);

  const onPointerDown = useCallback(
    (event: React.PointerEvent<HTMLElement>) => {
      if (event.button !== 0 || !engine.current?.aimOn) return false;
      event.preventDefault();
      return engine.current.mouseButton(true);
    },
    [],
  );
  const onPointerUp = useCallback((event: React.PointerEvent<HTMLElement>) => {
    if (event.button !== 0 || !engine.current?.aimOn) return false;
    return engine.current.mouseButton(false);
  }, []);

  const onBlur = useCallback(() => {
    // Aim keeps the pointer lock, which can move the focus; leave aim then.
    engine.current?.releaseAll();
  }, []);

  const refresh = useCallback(() => setAsks((count) => count + 1), []);

  return {
    on,
    editing,
    profile,
    playing: active !== null,
    package: pkg,
    aiming,
    onKeyDown,
    onKeyUp,
    onPointerDown,
    onPointerUp,
    onBlur,
    refresh,
  };
}

function sameProfile(
  a: KeymapProfile | null,
  b: KeymapProfile | null,
): boolean {
  if (a === null || b === null) return a === b;
  return a.id === b.id && a.updatedAt === b.updatedAt;
}
