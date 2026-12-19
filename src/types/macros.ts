/**
 * Macros: `src-tauri/src/macros/`. Positions are fractions of the screen,
 * from 0 to 1.
 */

export type TouchPhase = "down" | "move" | "up";

export type MacroAction =
  | { kind: "tap"; x: number; y: number }
  | { kind: "longPress"; x: number; y: number; holdMs: number }
  | {
      kind: "swipe";
      x: number;
      y: number;
      toX: number;
      toY: number;
      durationMs: number;
    }
  | { kind: "scroll"; x: number; y: number; toX: number; toY: number }
  | { kind: "touch"; phase: TouchPhase; x: number; y: number; finger: number }
  | { kind: "key"; key: string; longPress: boolean; times: number }
  | { kind: "text"; text: string }
  | { kind: "wait"; ms: number }
  | { kind: "launchApp"; package: string }
  | { kind: "shell"; command: string }
  | { kind: "screenshot" };

export type MacroKind = MacroAction["kind"];

/** Wait `delayMs`, then do the action. */
export type MacroStep = MacroAction & { delayMs: number };

export interface Macro {
  id: string;
  name: string;
  steps: MacroStep[];
  shortcut: string | null;
  createdAt: string;
  updatedAt: string;
}

/** A save: no id makes a new macro. */
export interface MacroDraft {
  id?: string;
  name: string;
  steps: MacroStep[];
  shortcut?: string | null;
}

export type MacroRepeat =
  | { mode: "times"; count: number }
  | { mode: "forever" }
  | { mode: "for"; ms: number };

export interface PlayOptions {
  speed: number;
  repeat: MacroRepeat;
  gapMs: number;
}

export type PlayTarget =
  | { kind: "devices"; deviceIds: string[] }
  | { kind: "syncGroup"; groupId: string }
  | { kind: "allRunning" };

export type PlayState = "playing" | "done" | "stopped" | "failed";

export interface DeviceRun {
  deviceId: string;
  state: PlayState;
  loopIndex: number;
  stepIndex: number;
  stepCount: number;
  loops: number | null;
  error: string | null;
}

export interface MacroRun {
  id: string;
  macroId: string;
  macroName: string;
  options: PlayOptions;
  startedAt: string;
  devices: DeviceRun[];
}

/** The `macro-device` event. */
export interface MacroDeviceEvent {
  runId: string;
  macroId: string;
  macroName: string;
  device: DeviceRun;
}

export interface MacroRecording {
  deviceId: string;
  startedAt: string;
  events: number;
  full: boolean;
}

export interface MacroState {
  macros: Macro[];
  recordings: MacroRecording[];
  runs: MacroRun[];
}
