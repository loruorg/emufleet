/**
 * The pure parts of the macro UI: new steps, times, shortcuts and the play
 * state of each device. No React and no Tauri, so `node --test` runs it.
 */

import type {
  DeviceRun,
  MacroDeviceEvent,
  MacroKind,
  MacroRun,
  MacroStep,
} from "../../types/macros.ts";

/** The kinds a person adds by hand, in menu order. */
export const ADDABLE: readonly MacroKind[] = [
  "tap",
  "swipe",
  "longPress",
  "key",
  "text",
  "wait",
  "launchApp",
  "shell",
  "screenshot",
];

export const SPEEDS = [0.25, 0.5, 1, 2, 4] as const;

/** A new step of a kind, with values that play as they are. */
export function blankStep(kind: MacroKind, delayMs = 300): MacroStep {
  switch (kind) {
    case "tap":
      return { kind, x: 0.5, y: 0.5, delayMs };
    case "longPress":
      return { kind, x: 0.5, y: 0.5, holdMs: 800, delayMs };
    case "swipe":
      return {
        kind,
        x: 0.5,
        y: 0.75,
        toX: 0.5,
        toY: 0.25,
        durationMs: 300,
        delayMs,
      };
    case "scroll":
      return { kind, x: 0.5, y: 0.6, toX: 0.5, toY: 0.4, delayMs };
    case "touch":
      return { kind, phase: "down", x: 0.5, y: 0.5, finger: 0, delayMs };
    case "key":
      return { kind, key: "HOME", longPress: false, times: 1, delayMs };
    case "text":
      return { kind, text: "", delayMs };
    case "wait":
      return { kind, ms: 1000, delayMs: 0 };
    case "launchApp":
      return { kind, package: "", delayMs };
    case "shell":
      return { kind, command: "", delayMs };
    case "screenshot":
      return { kind, delayMs };
  }
}

/** How long the action of a step takes at 1x, before the next delay. */
export function actionMs(step: MacroStep): number {
  switch (step.kind) {
    case "longPress":
      return step.holdMs;
    case "swipe":
      return step.durationMs;
    case "scroll":
      return 120;
    case "wait":
      return step.ms;
    default:
      return 0;
  }
}

/** How long one loop takes at `speed`. */
export function loopMs(steps: readonly MacroStep[], speed = 1): number {
  const total = steps.reduce(
    (sum, step) => sum + step.delayMs + actionMs(step),
    0,
  );
  return Math.round(total / speed);
}

/** `250 ms`, `1.2 s`, `3:05`. */
export function formatMs(ms: number): string {
  if (ms < 1000) return `${Math.round(ms)} ms`;
  if (ms < 60_000) {
    const seconds = ms / 1000;
    return `${seconds < 10 ? seconds.toFixed(1).replace(/\.0$/, "") : Math.round(seconds)} s`;
  }
  const total = Math.round(ms / 1000);
  const minutes = Math.floor(total / 60);
  return `${minutes}:${String(total % 60).padStart(2, "0")}`;
}

/** A fraction from a field, held from 0 to 1. `null` when not a number. */
export function readFraction(text: string): number | null {
  const value = Number(text.trim());
  if (text.trim() === "" || !Number.isFinite(value)) return null;
  return Math.min(1, Math.max(0, Math.round(value * 1000) / 1000));
}

/** A whole number of milliseconds from a field, from 0. */
export function readMs(text: string, max = 3_600_000): number | null {
  const value = Number(text.trim());
  if (text.trim() === "" || !Number.isFinite(value) || value < 0) return null;
  return Math.min(max, Math.round(value));
}

/** Move one step, for reorder. */
export function moveStep<T>(
  steps: readonly T[],
  from: number,
  to: number,
): T[] {
  if (from === to || from < 0 || from >= steps.length) return [...steps];
  const next = [...steps];
  const [moved] = next.splice(from, 1);
  next.splice(Math.max(0, Math.min(next.length, to)), 0, moved);
  return next;
}

interface KeyLike {
  key: string;
  code?: string;
  ctrlKey: boolean;
  metaKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
}

const MODIFIER_KEYS = new Set(["Control", "Meta", "Alt", "Shift", "OS"]);

/**
 * A key press as a shortcut, such as `Ctrl+Shift+1`. `null` for a modifier
 * alone, or a plain key without Ctrl, Alt or Cmd: those type into the device.
 * F1 to F12 may stand alone.
 */
export function shortcutOf(event: KeyLike): string | null {
  if (MODIFIER_KEYS.has(event.key)) return null;
  const digit = event.code?.match(/^Digit(\d)$/)?.[1];
  const letter = event.code?.match(/^Key([A-Z])$/)?.[1];
  const base =
    digit ??
    letter ??
    (event.key.length === 1 ? event.key.toUpperCase() : event.key);
  const function_key = /^F([1-9]|1[0-2])$/.test(base);
  if (!event.ctrlKey && !event.metaKey && !event.altKey && !function_key) {
    return null;
  }
  const parts: string[] = [];
  if (event.ctrlKey) parts.push("Ctrl");
  if (event.metaKey) parts.push("Cmd");
  if (event.altKey) parts.push("Alt");
  if (event.shiftKey) parts.push("Shift");
  parts.push(base);
  return parts.join("+");
}

/** The device run an event changes, merged into the runs by device. */
export function applyDeviceEvent(
  byDevice: Readonly<Record<string, PlayView>>,
  event: MacroDeviceEvent,
): Record<string, PlayView> {
  return {
    ...byDevice,
    [event.device.deviceId]: {
      runId: event.runId,
      macroId: event.macroId,
      macroName: event.macroName,
      ...event.device,
    },
  };
}

/** What one device plays, or last played. */
export interface PlayView extends DeviceRun {
  runId: string;
  macroId: string;
  macroName: string;
}

/** The newest run of each device, from a status read. */
export function viewsOf(runs: readonly MacroRun[]): Record<string, PlayView> {
  const views: Record<string, PlayView> = {};
  // Newest first: the first run seen for a device is its latest.
  for (const run of runs) {
    for (const device of run.devices) {
      if (views[device.deviceId]) continue;
      views[device.deviceId] = {
        runId: run.id,
        macroId: run.macroId,
        macroName: run.macroName,
        ...device,
      };
    }
  }
  return views;
}

/** A name that no macro has yet: `Recording 3`. */
export function freeName(base: string, taken: readonly string[]): string {
  const names = new Set(taken);
  for (let n = 1; n < 10_000; n += 1) {
    const name = `${base} ${n}`;
    if (!names.has(name)) return name;
  }
  return base;
}

/** The fraction of a run done, from 0 to 1, for a bar. `null` when it repeats without end. */
export function playedShare(view: DeviceRun): number | null {
  if (view.loops === null || view.stepCount === 0) return null;
  const done = view.loopIndex * view.stepCount + view.stepIndex + 1;
  return Math.min(1, done / (view.loops * view.stepCount));
}
