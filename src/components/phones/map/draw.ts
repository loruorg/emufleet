import type { City } from "@/components/phones/map/city-search";
import {
  type LatLon,
  type Size,
  toScreen,
  unitX,
  unitY,
  type View,
  worldSize,
} from "@/components/phones/map/view";
import { PATH_SIZE, type World } from "@/components/phones/map/world";

/** The tones of `phones.css`, read from the canvas itself. */
interface Tones {
  sea: string;
  land: string;
  town: string;
  text: string;
  mark: string;
}

export function readTones(element: HTMLElement): Tones {
  const style = getComputedStyle(element);
  const tone = (name: string) => style.getPropertyValue(name).trim();
  return {
    sea: tone("--map-sea"),
    land: tone("--map-land"),
    town: tone("--map-town"),
    text: tone("--map-text"),
    mark: tone("--map-mark"),
  };
}

export interface Scene {
  view: View;
  size: Size;
  world: World | null;
  cities: readonly City[];
  /** Where the phone is. Nothing may lie under its pin. */
  pin: LatLon;
  /** The way of a movement, or the one that a press would start. */
  track: readonly LatLon[];
  /** A way that has not started is dashed. */
  isPlanned: boolean;
}

const FONT = "500 11px system-ui, -apple-system, 'Segoe UI', sans-serif";
/** More names than this are noise in a window of a phone. */
const MAX_NAMES = 22;
/** Free space around a name. */
const AIR = 7;

/** From this zoom on the towns have a shape. */
const TOWNS_FROM = 5;

export function drawMap(
  canvas: HTMLCanvasElement,
  scene: Scene,
  tones: Tones,
): void {
  const context = canvas.getContext("2d");
  if (!context) return;
  const { view, size, world } = scene;
  const ratio = canvas.width / Math.max(1, size.width);
  context.setTransform(ratio, 0, 0, ratio, 0, 0);
  context.fillStyle = tones.sea;
  context.fillRect(0, 0, size.width, size.height);

  if (world) {
    const whole = worldSize(view.zoom);
    const scale = whole / PATH_SIZE;
    const left = size.width / 2 - unitX(view.longitude) * whole;
    const top = size.height / 2 - unitY(view.latitude) * whole;
    // The earth goes on past the date line.
    for (const turn of [-1, 0, 1]) {
      const x = left + turn * whole;
      if (x > size.width || x + whole < 0) continue;
      context.setTransform(
        ratio * scale,
        0,
        0,
        ratio * scale,
        ratio * x,
        ratio * top,
      );
      context.fillStyle = tones.land;
      context.fill(world.land, "evenodd");
      if (view.zoom >= TOWNS_FROM) {
        context.fillStyle = tones.town;
        context.fill(world.towns, "evenodd");
      }
      context.fillStyle = tones.sea;
      context.fill(world.lakes, "evenodd");
      // A border is a gap between two countries.
      context.strokeStyle = tones.sea;
      context.lineWidth = (view.zoom < 4 ? 0.8 : 1.4) / scale;
      context.lineJoin = "round";
      context.stroke(world.land);
    }
    context.setTransform(ratio, 0, 0, ratio, 0, 0);
  }

  drawTrack(context, scene, tones);
  drawNames(context, scene, tones);
}

function drawTrack(
  context: CanvasRenderingContext2D,
  { view, size, track, isPlanned }: Scene,
  tones: Tones,
) {
  if (track.length < 2) return;
  context.beginPath();
  for (const [index, point] of track.entries()) {
    const at = toScreen(point, view, size);
    if (index === 0) context.moveTo(at.x, at.y);
    else context.lineTo(at.x, at.y);
  }
  context.strokeStyle = tones.mark;
  context.lineWidth = 2.5;
  context.lineCap = "round";
  context.lineJoin = "round";
  context.setLineDash(isPlanned ? [1, 7] : []);
  context.stroke();
  context.setLineDash([]);
  const end = toScreen(track[track.length - 1], view, size);
  context.beginPath();
  context.arc(end.x, end.y, 4, 0, 2 * Math.PI);
  context.fillStyle = tones.land;
  context.fill();
  context.lineWidth = 2;
  context.stroke();
}

interface Box {
  left: number;
  right: number;
  top: number;
  bottom: number;
}

const touches = (a: Box, b: Box) =>
  a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;

/** The largest cities in view get their names first, as far as there is room. */
function drawNames(
  context: CanvasRenderingContext2D,
  { view, size, cities, pin }: Scene,
  tones: Tones,
) {
  context.font = FONT;
  context.textBaseline = "middle";
  context.lineJoin = "round";
  const middle = toScreen(pin, view, size);
  const taken: Box[] = [
    {
      left: middle.x - 12,
      right: middle.x + 12,
      top: middle.y - 30,
      bottom: middle.y + 4,
    },
    // The buttons and the scale lie over the map.
    {
      left: size.width - 50,
      right: size.width,
      top: size.height - 132,
      bottom: size.height,
    },
    { left: 0, right: 110, top: size.height - 30, bottom: size.height },
  ];
  // A view of the whole earth has room for the large ones only.
  const least = view.zoom < 3 ? 3000 : view.zoom < 5 ? 500 : 0;
  let drawn = 0;
  for (const city of cities) {
    if (drawn >= MAX_NAMES || city.people < least) break;
    const at = toScreen(city, view, size);
    if (at.x < 4 || at.x > size.width || at.y < 8 || at.y > size.height - 8)
      continue;
    const width = context.measureText(city.name).width;
    const box = {
      left: at.x - AIR,
      right: at.x + 8 + width + AIR,
      top: at.y - 7 - AIR / 2,
      bottom: at.y + 7 + AIR / 2,
    };
    if (box.right > size.width || taken.some((other) => touches(box, other)))
      continue;
    taken.push(box);
    drawn += 1;
    context.beginPath();
    context.arc(at.x, at.y, 2, 0, 2 * Math.PI);
    context.fillStyle = tones.text;
    context.fill();
    context.strokeStyle = tones.land;
    context.lineWidth = 3;
    context.strokeText(city.name, at.x + 7, at.y);
    context.fillText(city.name, at.x + 7, at.y);
  }
}
