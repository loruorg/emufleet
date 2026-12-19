/**
 * The pure part of game controls: where a control touches, how keys and
 * sticks move a joystick, how the mouse moves aim, which profile and control
 * a key or gamepad button picks, and the fingers of a pinch or a turn.
 *
 * No React and no Tauri here, so `model.test.mjs` runs it in Node.
 */

import type { Control, Fraction, KeymapProfile } from "@/types/keymap";
import type { TilePoint } from "@/types/stream";

/** The tile a fraction is sent in: 1 x 1, stretched to the screen. */
export function tilePoint(point: Fraction): TilePoint {
  return {
    tile: { width: 1, height: 1 },
    x: clamp01(point.x),
    y: clamp01(point.y),
    fit: "fill",
  };
}

export function clamp01(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.min(1, Math.max(0, value));
}

/* -------------------------------------------------------------------------
 * Joystick
 * ---------------------------------------------------------------------- */

export interface Vector {
  x: number;
  y: number;
}

export const ZERO: Vector = { x: 0, y: 0 };

/**
 * The stick direction four held keys give. Opposite keys cancel. A diagonal
 * has length 1, as a straight direction has, so the finger stays on the
 * joystick's edge.
 */
export function keyVector(
  held: ReadonlySet<string>,
  keys: { up: string; down: string; left: string; right: string },
): Vector {
  const x = (held.has(keys.right) ? 1 : 0) - (held.has(keys.left) ? 1 : 0);
  const y = (held.has(keys.down) ? 1 : 0) - (held.has(keys.up) ? 1 : 0);
  const length = Math.hypot(x, y);
  return length === 0 ? ZERO : { x: x / length, y: y / length };
}

/** A stick under this length is at rest. */
export const DEAD_ZONE = 0.18;

/**
 * A gamepad stick's axes as a direction of length 0 to 1. Inside the dead
 * zone it is zero; past it the length starts again from 0, so a small push
 * gives a small move.
 */
export function stickVector(x: number, y: number, dead = DEAD_ZONE): Vector {
  const length = Math.hypot(x, y);
  if (!Number.isFinite(length) || length <= dead) return ZERO;
  const scaled = Math.min(1, (length - dead) / (1 - dead));
  return { x: (x / length) * scaled, y: (y / length) * scaled };
}

export function isZero(vector: Vector): boolean {
  return vector.x === 0 && vector.y === 0;
}

/**
 * Where the joystick finger is for a direction. `radius` is a fraction of
 * the screen width; `aspect` is the screen's width over its height, so the
 * finger moves the same distance in pixels up as sideways.
 */
export function joystickPoint(
  center: Fraction,
  radius: number,
  direction: Vector,
  aspect: number,
): Fraction {
  return {
    x: clamp01(center.x + direction.x * radius),
    y: clamp01(center.y + direction.y * radius * aspect),
  };
}

/* -------------------------------------------------------------------------
 * Aim
 * ---------------------------------------------------------------------- */

/** Mouse pixels to screen widths, before the control's sensitivity. */
export const AIM_SCALE = 0.0012;

export interface AimStep {
  /** The finger after the move. */
  at: Fraction;
  /** True when the finger left the radius: lift it and put it down again at the anchor. */
  recenter: boolean;
}

/**
 * Move the aim finger by a mouse movement (`dx`, `dy` in CSS pixels). When
 * the finger would leave the circle of `radius` around the anchor, it goes
 * back to the anchor, so the camera can turn without end.
 */
export function aimStep(
  anchor: Fraction,
  finger: Fraction,
  dx: number,
  dy: number,
  radius: number,
  sensitivity: number,
  aspect: number,
): AimStep {
  const scale = AIM_SCALE * sensitivity;
  const next = {
    x: finger.x + dx * scale,
    y: finger.y + dy * scale * aspect,
  };
  const offX = next.x - anchor.x;
  const offY = (next.y - anchor.y) / aspect;
  if (
    Math.hypot(offX, offY) > radius ||
    next.x < 0 ||
    next.x > 1 ||
    next.y < 0 ||
    next.y > 1
  ) {
    return { at: anchor, recenter: true };
  }
  return { at: next, recenter: false };
}

/* -------------------------------------------------------------------------
 * Picking
 * ---------------------------------------------------------------------- */

/** Controls that a key starts. Joystick keys and the aim toggle are not here. */
export function controlsForKey(controls: Control[], code: string): Control[] {
  return controls.filter(
    (control) =>
      control.key === code &&
      control.kind !== "joystick" &&
      control.kind !== "aim",
  );
}

/** Controls that a gamepad button starts. */
export function controlsForButton(
  controls: Control[],
  button: number,
): Control[] {
  return controls.filter(
    (control) =>
      control.pad === button &&
      control.kind !== "joystick" &&
      control.kind !== "aim",
  );
}

/** The control a stick drives, if one is set to it. */
export function controlForStick(
  controls: Control[],
  stick: "left" | "right",
): Control | null {
  return (
    controls.find(
      (control) =>
        (control.kind === "joystick" || control.kind === "aim") &&
        control.stick === stick,
    ) ?? null
  );
}

/** Every key a profile uses, for "is this key taken" in the editor. */
export function keysOf(control: Control): string[] {
  if (control.kind === "joystick") {
    return [control.up, control.down, control.left, control.right];
  }
  return control.key ? [control.key] : [];
}

/**
 * The profile for an app on a device: for the app on this device, else for
 * the app on every device, else the device's fallback. The same rule as
 * `keymap::pick` in the backend.
 */
export function pickProfile(
  profiles: KeymapProfile[],
  deviceId: string,
  pkg: string | null,
): KeymapProfile | null {
  let best: KeymapProfile | null = null;
  let bestRank = 3;
  for (const profile of profiles) {
    let rank = 3;
    if (profile.package !== null && profile.package === pkg) {
      if (profile.deviceId === deviceId) rank = 0;
      else if (profile.deviceId === null) rank = 1;
    } else if (profile.package === null && profile.deviceId === deviceId) {
      rank = 2;
    }
    if (rank < bestRank) {
      best = profile;
      bestRank = rank;
    }
  }
  return best;
}

/* -------------------------------------------------------------------------
 * Two-finger gestures
 * ---------------------------------------------------------------------- */

/** The closest a pinch finger comes to the center, as a fraction of width. */
export const MIN_SPREAD = 0.04;

/**
 * The two fingers of a pinch or a turn, for a pointer at `pointer`. One
 * finger is under the pointer, the other is its mirror through the center.
 * With `turn`, the fingers keep the distance `spread` and follow only the
 * pointer's angle, so the gesture turns and does not zoom.
 */
export function twoFingers(
  pointer: Fraction,
  center: Fraction,
  aspect: number,
  turn: { spread: number } | null,
): [Fraction, Fraction] {
  // Work in units of screen width on both axes, so angles are true.
  let dx = pointer.x - center.x;
  let dy = (pointer.y - center.y) / aspect;
  let length = Math.hypot(dx, dy);
  if (length < 1e-6) {
    dx = 1;
    dy = 0;
    length = 1;
  }
  const want = turn ? turn.spread : Math.max(length, MIN_SPREAD);
  dx = (dx / length) * want;
  dy = (dy / length) * want;
  return [
    { x: clamp01(center.x + dx), y: clamp01(center.y + dy * aspect) },
    { x: clamp01(center.x - dx), y: clamp01(center.y - dy * aspect) },
  ];
}

/** The distance of a point from the center, in screen widths. */
export function spreadOf(
  pointer: Fraction,
  center: Fraction,
  aspect: number,
): number {
  return Math.max(
    MIN_SPREAD,
    Math.hypot(pointer.x - center.x, (pointer.y - center.y) / aspect),
  );
}

/** How far one wheel pixel zooms. */
const WHEEL_ZOOM = 0.004;
/** The widest and narrowest a wheel pinch goes, in screen widths. */
export const WHEEL_SPREAD = { start: 0.14, min: 0.03, max: 0.45 };

/**
 * The spread of a wheel pinch after a wheel step. Wheel up (a negative
 * `deltaY`, or a trackpad spread) zooms in: the fingers move apart.
 */
export function wheelSpread(spread: number, deltaY: number): number {
  const next = spread * Math.exp(-deltaY * WHEEL_ZOOM);
  return Math.min(WHEEL_SPREAD.max, Math.max(WHEEL_SPREAD.min, next));
}

/* -------------------------------------------------------------------------
 * Labels
 * ---------------------------------------------------------------------- */

const KEY_NAMES: Record<string, string> = {
  Space: "Space",
  Enter: "Enter",
  Tab: "Tab",
  Backquote: "`",
  Minus: "-",
  Equal: "=",
  BracketLeft: "[",
  BracketRight: "]",
  Backslash: "\\",
  Semicolon: ";",
  Quote: "'",
  Comma: ",",
  Period: ".",
  Slash: "/",
  ArrowUp: "↑",
  ArrowDown: "↓",
  ArrowLeft: "←",
  ArrowRight: "→",
  ShiftLeft: "Shift",
  ShiftRight: "Shift",
  ControlLeft: "Ctrl",
  ControlRight: "Ctrl",
  AltLeft: "Alt",
  AltRight: "Alt",
  CapsLock: "Caps",
  Backspace: "⌫",
};

/** A short label for a `KeyboardEvent.code`: `KeyW` is W, `Digit1` is 1. */
export function keyLabel(code: string | null): string {
  if (!code) return "";
  if (KEY_NAMES[code]) return KEY_NAMES[code];
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit\d$/.test(code)) return code.slice(5);
  if (/^Numpad\d$/.test(code)) return `Num ${code.slice(6)}`;
  return code;
}

/** Standard mapping buttons, as the common pad prints them. */
const PAD_NAMES = [
  "A",
  "B",
  "X",
  "Y",
  "LB",
  "RB",
  "LT",
  "RT",
  "Back",
  "Start",
  "LS",
  "RS",
  "Up",
  "Down",
  "Left",
  "Right",
  "Home",
];

export function padLabel(button: number | null): string {
  if (button === null) return "";
  return PAD_NAMES[button] ?? `B${button}`;
}

/**
 * Buttons pressed now from a gamepad's button values. A trigger counts as
 * pressed past half way, so an analog trigger acts as a button.
 */
export function pressedButtons(
  buttons: readonly { pressed: boolean; value: number }[],
): Set<number> {
  const pressed = new Set<number>();
  buttons.forEach((button, index) => {
    if (button.pressed || button.value > 0.5) pressed.add(index);
  });
  return pressed;
}

/** The first button pressed now that was not pressed before, for "press a button". */
export function newlyPressed(
  before: ReadonlySet<number>,
  now: ReadonlySet<number>,
): number | null {
  for (const button of now) if (!before.has(button)) return button;
  return null;
}

/** A new control id that is not in `controls`. */
export function newControlId(controls: Control[], kind: string): string {
  const taken = new Set(controls.map((control) => control.id));
  for (let n = 1; ; n += 1) {
    const id = `${kind}-${n}`;
    if (!taken.has(id)) return id;
  }
}
