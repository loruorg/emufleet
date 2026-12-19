/**
 * Game controls (keymap profiles). Mirrors `src-tauri/src/keymap`.
 *
 * Positions are fractions of the screen as it shows: 0 to 1 on each side.
 */

export interface Fraction {
  x: number;
  y: number;
}

export type Stick = "left" | "right";

export type Action =
  | { kind: "tap" }
  | { kind: "hold" }
  | { kind: "repeat"; rate: number }
  | { kind: "swipe"; to: Fraction; ms: number }
  | {
      kind: "joystick";
      radius: number;
      up: string;
      down: string;
      left: string;
      right: string;
      stick: Stick | null;
    }
  | { kind: "aim"; radius: number; sensitivity: number; stick: Stick | null }
  | { kind: "fire" };

export type ControlKind = Action["kind"];

export type Control = Action & {
  id: string;
  x: number;
  y: number;
  /** `KeyboardEvent.code`, such as `KeyW`. */
  key: string | null;
  /** Gamepad button, standard mapping index. */
  pad: number | null;
};

export interface KeymapProfile {
  id: string;
  name: string;
  /** The app. `null` makes the profile the device's fallback. */
  package: string | null;
  /** The device. `null` is every device. */
  deviceId: string | null;
  controls: Control[];
  updatedAt: string;
}

export type HintMode = "show" | "fade" | "hide";

export interface KeymapSettings {
  hints: HintMode;
}

export interface Keymaps {
  profiles: KeymapProfile[];
  settings: KeymapSettings;
}

/** From `keymap_foreground`. */
export interface Foreground {
  package: string | null;
  profile: KeymapProfile | null;
}
