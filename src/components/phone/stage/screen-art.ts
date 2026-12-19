import * as THREE from "three";

import { firstPending } from "@/components/fleet-strip/barriers";
import type { DeviceStatus } from "@/types/device";

import type { ArtTones } from "./tones";

/**
 * What a slab's screen shows when there is no live frame to put on it.
 *
 * Drawn on a canvas in the ramp tokens, so the stage never shows a stock
 * image or an invented app. Every picture here is a STATE: a lit screen is a
 * running device, the barrier ladder is a boot, the hatch is an error. A
 * stopped device has no art at all; its glass stays black.
 */

const W = 360;
const H = 780;

function canvas(): [HTMLCanvasElement, CanvasRenderingContext2D] {
  const element = document.createElement("canvas");
  element.width = W;
  element.height = H;
  const context = element.getContext("2d");
  if (!context) throw new Error("2D canvas is unavailable");
  return [element, context];
}

function roundRect(
  context: CanvasRenderingContext2D,
  x: number,
  y: number,
  width: number,
  height: number,
  radius: number,
) {
  context.beginPath();
  context.roundRect(x, y, width, height, radius);
}

/** A running device that has not sent a frame yet: the clock and its name. */
function drawLit(
  context: CanvasRenderingContext2D,
  label: string,
  { paper }: ArtTones,
) {
  context.fillStyle = paper.ground;
  context.fillRect(0, 0, W, H);

  const now = new Date();
  context.textAlign = "center";
  context.textBaseline = "middle";
  context.fillStyle = paper.ink;
  context.font = "300 74px system-ui, sans-serif";
  context.fillText(
    `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`,
    W / 2,
    170,
  );
  context.fillStyle = paper.muted;
  context.font = "500 15px system-ui, sans-serif";
  context.fillText(label, W / 2, 222);
  context.textAlign = "start";
}

/** The logo: two offset rounded slabs, cut where they overlap. */
const MARK =
  "M9 2H15A3.5 3.5 0 0 1 18.5 5.5V19.5A3.5 3.5 0 0 1 15 23H9A3.5 3.5 0 0 1 5.5 19.5V5.5A3.5 3.5 0 0 1 9 2ZM17 9H23A3.5 3.5 0 0 1 26.5 12.5V26.5A3.5 3.5 0 0 1 23 30H17A3.5 3.5 0 0 1 13.5 26.5V12.5A3.5 3.5 0 0 1 17 9Z";

/**
 * The boot: the mark, and the four barriers as rungs. `ladder` is a barrier
 * mask (`barrierMask`): each passed barrier is a full rung, and the sweep
 * runs on the first one not passed.
 */
function drawBoot(
  context: CanvasRenderingContext2D,
  ladder: number,
  time: number,
  { night }: ArtTones,
) {
  const pending = firstPending(ladder);
  context.fillStyle = night.ground;
  context.fillRect(0, 0, W, H);

  context.save();
  context.translate(W / 2 - 46, H / 2 - 120);
  context.scale(2.9, 2.9);
  context.fillStyle = night.ink;
  context.fill(new Path2D(MARK), "evenodd");
  context.restore();

  const rungWidth = 52;
  const gap = 12;
  const left = (W - (rungWidth * 4 + gap * 3)) / 2;
  for (let index = 0; index < 4; index += 1) {
    const x = left + index * (rungWidth + gap);
    context.fillStyle = night.track;
    roundRect(context, x, H / 2 + 40, rungWidth, 6, 3);
    context.fill();
    if ((ladder & (1 << index)) !== 0) {
      context.fillStyle = night.ink;
      roundRect(context, x, H / 2 + 40, rungWidth, 6, 3);
      context.fill();
    } else if (index === pending) {
      const sweep = (time * 0.9) % 1;
      context.fillStyle = night.muted;
      roundRect(context, x, H / 2 + 40, rungWidth * sweep, 6, 3);
      context.fill();
    }
  }
}

/** An error: the glass hatched at the house 45 degrees, with one bar. */
function drawError(context: CanvasRenderingContext2D, { night }: ArtTones) {
  context.fillStyle = night.ground;
  context.fillRect(0, 0, W, H);
  context.strokeStyle = night.raised;
  context.lineWidth = 6;
  for (let offset = -H; offset < W + H; offset += 26) {
    context.beginPath();
    context.moveTo(offset, 0);
    context.lineTo(offset + H, H);
    context.stroke();
  }
  context.fillStyle = night.ink;
  roundRect(context, W / 2 - 8, H / 2 - 70, 16, 96, 8);
  context.fill();
  context.beginPath();
  context.arc(W / 2, H / 2 + 56, 10, 0, Math.PI * 2);
  context.fill();
}

/**
 * A canvas texture for one slab. `draw` repaints it; the caller decides how
 * often (once for a still state, at 10 fps for a boot).
 */
export class ScreenArt {
  readonly texture: THREE.CanvasTexture;
  private readonly context: CanvasRenderingContext2D;

  constructor() {
    const [element, context] = canvas();
    this.context = context;
    this.texture = new THREE.CanvasTexture(element);
    this.texture.colorSpace = THREE.SRGBColorSpace;
    this.texture.generateMipmaps = false;
    this.texture.minFilter = THREE.LinearFilter;
    this.texture.magFilter = THREE.LinearFilter;
  }

  /** `ladder` is the barrier mask from `barrierMask`. */
  draw(
    status: DeviceStatus,
    ladder: number,
    time: number,
    label: string,
    tones: ArtTones,
  ) {
    if (status === "booting") drawBoot(this.context, ladder, time, tones);
    else if (status === "error") drawError(this.context, tones);
    else drawLit(this.context, label, tones);
    this.texture.needsUpdate = true;
  }

  dispose() {
    this.texture.dispose();
  }
}

/**
 * A soft round shadow for the floor under a slab, from `black` at the centre
 * to transparent at the rim. The material sets its strength. One texture,
 * shared.
 */
let shadow: THREE.CanvasTexture | null = null;
export function shadowTexture(black: string): THREE.CanvasTexture {
  if (shadow) return shadow;
  const element = document.createElement("canvas");
  element.width = 128;
  element.height = 128;
  const context = element.getContext("2d");
  if (context) {
    const gradient = context.createRadialGradient(64, 64, 4, 64, 64, 64);
    gradient.addColorStop(0, black);
    gradient.addColorStop(1, "transparent");
    context.fillStyle = gradient;
    context.fillRect(0, 0, 128, 128);
  }
  shadow = new THREE.CanvasTexture(element);
  return shadow;
}
