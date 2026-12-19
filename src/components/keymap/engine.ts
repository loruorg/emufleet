/**
 * Game controls at play: keys, mouse and gamepad in, touch fingers out.
 *
 * Each held contact has its own finger id, so a joystick, aim and taps are
 * down at the same time. Fingers 2 to 9 are for game controls; 0 and 1 stay
 * with the mouse and its pinch. Every finger goes out as a normal pointer
 * step (`send_pointer` with a finger), so sync groups and input hooks see
 * game input as they see a click.
 *
 * No React and no Tauri here: the hook in `use-keymap.ts` feeds events in
 * and sends the steps out.
 */

import type { InputStep } from "@/components/canvas/input-queue";
import type { Control, Fraction, KeymapProfile } from "@/types/keymap";
import type { PointerPhase } from "@/types/stream";
import {
  aimStep,
  controlForStick,
  controlsForButton,
  controlsForKey,
  isZero,
  joystickPoint,
  keyVector,
  type Vector,
  ZERO,
} from "./model.ts";

/** Finger ids for game controls. */
export const FINGERS = [2, 3, 4, 5, 6, 7, 8, 9];
/** How long a tap holds its finger down. */
export const TAP_MS = 60;
/** The time between two points of a swipe: one frame at 60 Hz. */
const SWIPE_STEP_MS = 16;
/** How far a stick at full push moves aim each frame, in mouse pixels. */
const STICK_AIM_PX = 16;

type JoystickControl = Extract<Control, { kind: "joystick" }>;
type AimControl = Extract<Control, { kind: "aim" }>;

interface Contact {
  finger: number;
  at: Fraction;
}

export interface EngineHooks {
  /** Send one pointer step. */
  send: (step: Extract<InputStep, { kind: "pointer" }>) => void;
  /** The screen's width over its height. */
  aspect: () => number;
  /** True when steps should go live to the sync group the device leads. */
  sync: () => boolean;
  /** Aim mode turned on or off. */
  onAim?: (on: boolean) => void;
}

export class KeymapEngine {
  private profile: KeymapProfile | null = null;
  private readonly hooks: EngineHooks;
  private readonly contacts = new Map<string, Contact>();
  private readonly held = new Set<string>();
  private readonly timers = new Map<string, ReturnType<typeof setTimeout>>();
  private sticks: { left: Vector; right: Vector } = { left: ZERO, right: ZERO };
  private buttons = new Set<number>();
  private aiming = false;
  private serial = 0;

  constructor(hooks: EngineHooks) {
    this.hooks = hooks;
  }

  get aimOn(): boolean {
    return this.aiming;
  }

  get active(): KeymapProfile | null {
    return this.profile;
  }

  /** Use another profile. Every finger lifts first. */
  setProfile(profile: KeymapProfile | null) {
    if (profile === this.profile) return;
    this.releaseAll();
    this.profile = profile;
  }

  private get controls(): Control[] {
    return this.profile?.controls ?? [];
  }

  /* --- fingers --------------------------------------------------------- */

  private freeFinger(): number | null {
    const used = new Set([...this.contacts.values()].map((c) => c.finger));
    return FINGERS.find((finger) => !used.has(finger)) ?? null;
  }

  private step(phase: PointerPhase, contact: Contact) {
    this.hooks.send({
      kind: "pointer",
      phase,
      at: {
        tile: { width: 1, height: 1 },
        x: contact.at.x,
        y: contact.at.y,
        fit: "fill",
      },
      finger: contact.finger,
      sync: this.hooks.sync(),
    });
  }

  private down(slot: string, at: Fraction): boolean {
    if (this.contacts.has(slot)) return true;
    const finger = this.freeFinger();
    if (finger === null) return false;
    const contact = { finger, at };
    this.contacts.set(slot, contact);
    this.step("down", contact);
    return true;
  }

  private move(slot: string, at: Fraction) {
    const contact = this.contacts.get(slot);
    if (!contact) return;
    contact.at = at;
    this.step("move", contact);
  }

  private up(slot: string) {
    const contact = this.contacts.get(slot);
    if (!contact) return;
    this.contacts.delete(slot);
    this.step("up", contact);
  }

  private clearTimer(slot: string) {
    const timer = this.timers.get(slot);
    if (timer !== undefined) {
      clearTimeout(timer);
      clearInterval(timer);
      this.timers.delete(slot);
    }
  }

  /** Lift every finger and forget every held key and button. */
  releaseAll() {
    for (const slot of [...this.timers.keys()]) this.clearTimer(slot);
    for (const slot of [...this.contacts.keys()]) this.up(slot);
    this.held.clear();
    this.buttons = new Set();
    this.sticks = { left: ZERO, right: ZERO };
    this.setAim(false);
  }

  /* --- controls -------------------------------------------------------- */

  private tap(at: Fraction) {
    const slot = `tap-${(this.serial += 1)}`;
    if (!this.down(slot, at)) return;
    this.timers.set(
      slot,
      setTimeout(() => {
        this.timers.delete(slot);
        this.up(slot);
      }, TAP_MS),
    );
  }

  private swipe(control: Extract<Control, { kind: "swipe" }>) {
    const slot = `swipe-${(this.serial += 1)}`;
    const from = { x: control.x, y: control.y };
    if (!this.down(slot, from)) return;
    const steps = Math.max(2, Math.round(control.ms / SWIPE_STEP_MS));
    let n = 0;
    const next = () => {
      n += 1;
      const t = n / steps;
      this.move(slot, {
        x: from.x + (control.to.x - from.x) * t,
        y: from.y + (control.to.y - from.y) * t,
      });
      if (n < steps) {
        this.timers.set(slot, setTimeout(next, SWIPE_STEP_MS));
      } else {
        this.timers.delete(slot);
        this.up(slot);
      }
    };
    this.timers.set(slot, setTimeout(next, SWIPE_STEP_MS));
  }

  /** A key or button that starts `control` went down. */
  private press(control: Control, source: string) {
    const at = { x: control.x, y: control.y };
    const slot = `${control.id}:${source}`;
    switch (control.kind) {
      case "tap":
        this.tap(at);
        return;
      case "hold":
      case "fire":
        this.down(slot, at);
        return;
      case "repeat": {
        this.tap(at);
        const every = Math.max(1000 / control.rate, TAP_MS * 2);
        this.clearTimer(slot);
        this.timers.set(
          slot,
          setInterval(() => this.tap(at), every),
        );
        return;
      }
      case "swipe":
        this.swipe(control);
        return;
      default:
        return;
    }
  }

  /** A key or button that started `control` went up. */
  private release(control: Control, source: string) {
    const slot = `${control.id}:${source}`;
    if (control.kind === "repeat") this.clearTimer(slot);
    if (control.kind === "hold" || control.kind === "fire") this.up(slot);
  }

  /** Put the joystick finger where its keys and stick point now. */
  private drive(control: JoystickControl) {
    const slot = `joy:${control.id}`;
    const stick = control.stick === null ? ZERO : this.sticks[control.stick];
    const direction = isZero(stick) ? keyVector(this.held, control) : stick;
    if (isZero(direction)) {
      this.up(slot);
      return;
    }
    const center = { x: control.x, y: control.y };
    const at = joystickPoint(
      center,
      control.radius,
      direction,
      this.hooks.aspect(),
    );
    if (!this.contacts.has(slot)) {
      // Down at the center first: a game's joystick starts where it is touched.
      if (!this.down(slot, center)) return;
    }
    this.move(slot, at);
  }

  private joysticks(): JoystickControl[] {
    return this.controls.filter(
      (control): control is JoystickControl => control.kind === "joystick",
    );
  }

  private aimControl(): AimControl | null {
    return (
      this.controls.find(
        (control): control is AimControl => control.kind === "aim",
      ) ?? null
    );
  }

  /* --- aim ------------------------------------------------------------- */

  /** Turn aim mode on or off. Off lifts the aim finger. */
  setAim(on: boolean) {
    const aim = this.aimControl();
    const next = on && aim !== null;
    if (next === this.aiming) return;
    this.aiming = next;
    if (next && aim) this.down("aim", { x: aim.x, y: aim.y });
    if (!next) {
      this.up("aim");
      for (const control of this.controls) {
        if (control.kind === "fire") this.release(control, "mouse");
      }
    }
    this.hooks.onAim?.(next);
  }

  /** Move aim by a mouse movement in CSS pixels. */
  private nudge(slot: string, dx: number, dy: number) {
    const aim = this.aimControl();
    const contact = this.contacts.get(slot);
    if (!aim || !contact) return;
    const anchor = { x: aim.x, y: aim.y };
    const step = aimStep(
      anchor,
      contact.at,
      dx,
      dy,
      aim.radius,
      aim.sensitivity,
      this.hooks.aspect(),
    );
    if (step.recenter) {
      this.up(slot);
      this.down(slot, anchor);
      return;
    }
    this.move(slot, step.at);
  }

  /* --- input in -------------------------------------------------------- */

  /** A key went down. Returns `true` when the profile uses it. */
  keyDown(code: string): boolean {
    if (!this.profile) return false;
    if (code === "Escape" && this.aiming) {
      this.setAim(false);
      return true;
    }
    if (this.held.has(code)) return this.uses(code);
    let used = false;
    const aim = this.aimControl();
    if (aim?.key === code) {
      this.setAim(!this.aiming);
      used = true;
    }
    this.held.add(code);
    for (const joystick of this.joysticks()) {
      if (
        [joystick.up, joystick.down, joystick.left, joystick.right].includes(
          code,
        )
      ) {
        this.drive(joystick);
        used = true;
      }
    }
    for (const control of controlsForKey(this.controls, code)) {
      this.press(control, `key:${code}`);
      used = true;
    }
    if (!used) this.held.delete(code);
    return used;
  }

  /** A key went up. Returns `true` when the profile uses it. */
  keyUp(code: string): boolean {
    if (!this.held.delete(code)) return false;
    for (const joystick of this.joysticks()) {
      if (
        [joystick.up, joystick.down, joystick.left, joystick.right].includes(
          code,
        )
      ) {
        this.drive(joystick);
      }
    }
    for (const control of controlsForKey(this.controls, code)) {
      this.release(control, `key:${code}`);
    }
    return true;
  }

  private uses(code: string): boolean {
    return (
      this.aimControl()?.key === code ||
      this.joysticks().some((j) =>
        [j.up, j.down, j.left, j.right].includes(code),
      ) ||
      controlsForKey(this.controls, code).length > 0
    );
  }

  /** The mouse moved by `dx`, `dy` CSS pixels while aim mode is on. */
  mouseMove(dx: number, dy: number) {
    if (this.aiming) this.nudge("aim", dx, dy);
  }

  /** The left button went down or up. Returns `true` when aim mode used it. */
  mouseButton(down: boolean): boolean {
    if (!this.aiming) return false;
    for (const control of this.controls) {
      if (control.kind !== "fire") continue;
      if (down) this.press(control, "mouse");
      else this.release(control, "mouse");
    }
    return true;
  }

  /**
   * One gamepad frame: both sticks and the buttons held now. Call it each
   * animation frame while a gamepad is connected.
   */
  pad(left: Vector, right: Vector, pressed: ReadonlySet<number>) {
    if (!this.profile) return;
    const before = this.sticks;
    this.sticks = { left, right };
    for (const side of ["left", "right"] as const) {
      const control = controlForStick(this.controls, side);
      if (!control) continue;
      if (control.kind === "joystick") {
        const was = before[side];
        if (!isZero(this.sticks[side]) || !isZero(was)) this.drive(control);
      } else if (control.kind === "aim") {
        this.stickAim(this.sticks[side]);
      }
    }
    for (const button of pressed) {
      if (this.buttons.has(button)) continue;
      const aim = this.aimControl();
      if (aim?.pad === button) this.setAim(!this.aiming);
      for (const control of controlsForButton(this.controls, button)) {
        this.press(control, `pad:${button}`);
      }
    }
    for (const button of this.buttons) {
      if (pressed.has(button)) continue;
      for (const control of controlsForButton(this.controls, button)) {
        this.release(control, `pad:${button}`);
      }
    }
    this.buttons = new Set(pressed);
  }

  /**
   * A stick moves aim at a speed. Outside aim mode the stick holds its own
   * finger at the anchor while it is pushed, so a gamepad aims with no
   * toggle.
   */
  private stickAim(direction: Vector) {
    const slot = this.aiming ? "aim" : "stick-aim";
    if (isZero(direction)) {
      if (!this.aiming) this.up("stick-aim");
      return;
    }
    const aim = this.aimControl();
    if (!aim) return;
    if (!this.contacts.has(slot) && !this.down(slot, { x: aim.x, y: aim.y })) {
      return;
    }
    this.nudge(slot, direction.x * STICK_AIM_PX, direction.y * STICK_AIM_PX);
  }

  /** Finger ids down now, for tests and the hints. */
  fingersDown(): number[] {
    return [...this.contacts.values()].map((contact) => contact.finger);
  }
}
