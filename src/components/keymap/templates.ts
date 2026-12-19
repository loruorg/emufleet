/**
 * Starter profiles. Positions are fractions of the screen, placed where most
 * games of the kind put their buttons.
 */

import type { Control } from "@/types/keymap";

export type TemplateId = "shooter" | "moba" | "runner";

export const TEMPLATE_IDS: TemplateId[] = ["shooter", "moba", "runner"];

/** Standard mapping gamepad buttons. */
const PAD = {
  a: 0,
  b: 1,
  x: 2,
  y: 3,
  lb: 4,
  rb: 5,
  lt: 6,
  rt: 7,
  up: 12,
  down: 13,
  left: 14,
  right: 15,
} as const;

export const WASD = {
  up: "KeyW",
  down: "KeyS",
  left: "KeyA",
  right: "KeyD",
};

const tap = (
  id: string,
  x: number,
  y: number,
  key: string,
  pad: number | null,
): Control => ({ id, kind: "tap", x, y, key, pad });

const swipe = (
  id: string,
  to: { x: number; y: number },
  key: string,
  pad: number,
): Control => ({
  id,
  kind: "swipe",
  x: 0.5,
  y: 0.6,
  to,
  ms: 120,
  key,
  pad,
});

export function templateControls(id: TemplateId): Control[] {
  switch (id) {
    case "shooter":
      return [
        {
          id: "move",
          kind: "joystick",
          x: 0.16,
          y: 0.72,
          radius: 0.08,
          ...WASD,
          stick: "left",
          key: null,
          pad: null,
        },
        {
          id: "aim",
          kind: "aim",
          x: 0.62,
          y: 0.42,
          radius: 0.14,
          sensitivity: 1,
          stick: "right",
          key: "Backquote",
          pad: PAD.lb,
        },
        {
          id: "fire",
          kind: "fire",
          x: 0.84,
          y: 0.6,
          key: null,
          pad: PAD.rt,
        },
        tap("jump", 0.92, 0.8, "Space", PAD.a),
        tap("reload", 0.76, 0.88, "KeyR", PAD.x),
        {
          id: "crouch",
          kind: "hold",
          x: 0.86,
          y: 0.9,
          key: "KeyC",
          pad: PAD.b,
        },
      ];
    case "moba":
      return [
        {
          id: "move",
          kind: "joystick",
          x: 0.14,
          y: 0.74,
          radius: 0.09,
          ...WASD,
          stick: "left",
          key: null,
          pad: null,
        },
        tap("attack", 0.9, 0.82, "Space", PAD.a),
        tap("skill-1", 0.74, 0.86, "KeyQ", PAD.x),
        tap("skill-2", 0.78, 0.68, "KeyE", PAD.y),
        tap("skill-3", 0.88, 0.6, "KeyR", PAD.b),
        tap("skill-4", 0.66, 0.92, "KeyF", PAD.rb),
      ];
    case "runner":
      return [
        swipe("up", { x: 0.5, y: 0.35 }, "ArrowUp", PAD.up),
        swipe("down", { x: 0.5, y: 0.85 }, "ArrowDown", PAD.down),
        swipe("left", { x: 0.25, y: 0.6 }, "ArrowLeft", PAD.left),
        swipe("right", { x: 0.75, y: 0.6 }, "ArrowRight", PAD.right),
      ];
  }
}
