/**
 * App icons for the dev harness. Drawn on a canvas, original work: one shape
 * on one color. No real product, logo or icon.
 */

type Ctx = OffscreenCanvasRenderingContext2D;

const SIZE = 192;

export type IconArt =
  | "notes"
  | "weather"
  | "chess"
  | "music"
  | "maps"
  | "calendar"
  | "clock"
  | "reader"
  | "camera"
  | "radio"
  | "recipes"
  | "chat";

const disc = (ctx: Ctx, x: number, y: number, r: number) => {
  ctx.beginPath();
  ctx.arc(x, y, r, 0, Math.PI * 2);
  ctx.fill();
};

const box = (
  ctx: Ctx,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
) => {
  ctx.beginPath();
  ctx.roundRect(x, y, w, h, r);
  ctx.fill();
};

const line = (ctx: Ctx, width: number, points: [number, number][]) => {
  ctx.lineWidth = width;
  ctx.beginPath();
  for (const [x, y] of points) ctx.lineTo(x, y);
  ctx.stroke();
};

/** Colors of the ground and the mark, then the mark on a 100 unit square. */
const ART: Record<IconArt, [string, string, string, (ctx: Ctx) => void]> = {
  notes: [
    "#ffd84d",
    "#ffb800",
    "#4a3300",
    (ctx) => {
      line(ctx, 7, [
        [28, 36],
        [72, 36],
      ]);
      line(ctx, 7, [
        [28, 51],
        [72, 51],
      ]);
      line(ctx, 7, [
        [28, 66],
        [54, 66],
      ]);
    },
  ],
  weather: [
    "#5db8ff",
    "#1f7ae0",
    "#ffffff",
    (ctx) => {
      ctx.fillStyle = "#ffe27a";
      disc(ctx, 62, 38, 15);
      ctx.fillStyle = "#ffffff";
      disc(ctx, 38, 60, 14);
      disc(ctx, 55, 55, 17);
      box(ctx, 26, 58, 48, 16, 8);
    },
  ],
  chess: [
    "#f3ede2",
    "#d9cdb8",
    "#2b2622",
    (ctx) => {
      disc(ctx, 50, 33, 11);
      ctx.beginPath();
      ctx.moveTo(43, 42);
      ctx.lineTo(57, 42);
      ctx.lineTo(64, 68);
      ctx.lineTo(36, 68);
      ctx.fill();
      box(ctx, 30, 68, 40, 9, 4);
    },
  ],
  music: [
    "#ff5f7e",
    "#d61f69",
    "#ffffff",
    (ctx) => {
      disc(ctx, 37, 66, 10);
      disc(ctx, 66, 60, 10);
      line(ctx, 6, [
        [44, 66],
        [44, 32],
        [73, 26],
        [73, 60],
      ]);
    },
  ],
  maps: [
    "#3ddc97",
    "#0f9d6b",
    "#ffffff",
    (ctx) => {
      disc(ctx, 50, 42, 18);
      ctx.beginPath();
      ctx.moveTo(34, 50);
      ctx.lineTo(66, 50);
      ctx.lineTo(50, 76);
      ctx.fill();
      ctx.fillStyle = "#0f9d6b";
      disc(ctx, 50, 42, 7);
    },
  ],
  calendar: [
    "#ffffff",
    "#ececf4",
    "#ff4b3e",
    (ctx) => {
      box(ctx, 24, 26, 52, 14, 5);
      ctx.fillStyle = "#30343f";
      for (let row = 0; row < 2; row += 1)
        for (let column = 0; column < 3; column += 1)
          box(ctx, 26 + column * 18, 48 + row * 15, 11, 9, 3);
    },
  ],
  clock: [
    "#22252e",
    "#0d0f14",
    "#ffffff",
    (ctx) => {
      disc(ctx, 50, 50, 28);
      ctx.strokeStyle = "#0d0f14";
      line(ctx, 5, [
        [50, 34],
        [50, 50],
        [62, 57],
      ]);
      ctx.fillStyle = "#ff8a00";
      disc(ctx, 50, 50, 4);
    },
  ],
  reader: [
    "#8f6bff",
    "#5a31d6",
    "#ffffff",
    (ctx) => {
      ctx.beginPath();
      ctx.moveTo(50, 36);
      ctx.quadraticCurveTo(38, 26, 22, 32);
      ctx.lineTo(22, 68);
      ctx.quadraticCurveTo(38, 62, 50, 72);
      ctx.quadraticCurveTo(62, 62, 78, 68);
      ctx.lineTo(78, 32);
      ctx.quadraticCurveTo(62, 26, 50, 36);
      ctx.fill();
      ctx.strokeStyle = "#5a31d6";
      line(ctx, 4, [
        [50, 36],
        [50, 70],
      ]);
    },
  ],
  camera: [
    "#ff9d5c",
    "#f0542d",
    "#ffffff",
    (ctx) => {
      box(ctx, 22, 34, 56, 38, 9);
      box(ctx, 40, 27, 20, 12, 4);
      ctx.fillStyle = "#f0542d";
      disc(ctx, 50, 53, 13);
      ctx.fillStyle = "#ffffff";
      disc(ctx, 50, 53, 6);
    },
  ],
  radio: [
    "#19c5cf",
    "#087f9c",
    "#ffffff",
    (ctx) => {
      disc(ctx, 50, 54, 7);
      ctx.lineWidth = 6;
      for (const r of [18, 30]) {
        ctx.beginPath();
        ctx.arc(50, 54, r, Math.PI * 1.2, Math.PI * 1.8);
        ctx.stroke();
      }
      line(ctx, 6, [
        [50, 60],
        [50, 76],
      ]);
    },
  ],
  recipes: [
    "#b8e04a",
    "#6fa80f",
    "#ffffff",
    (ctx) => {
      box(ctx, 26, 46, 48, 28, 10);
      box(ctx, 22, 40, 56, 9, 4);
      box(ctx, 44, 30, 12, 8, 4);
    },
  ],
  chat: [
    "#4f8bff",
    "#2456e6",
    "#ffffff",
    (ctx) => {
      box(ctx, 24, 28, 52, 36, 14);
      ctx.beginPath();
      ctx.moveTo(34, 58);
      ctx.lineTo(34, 76);
      ctx.lineTo(52, 60);
      ctx.fill();
    },
  ],
};

/** Android gives each icon its own outline, so two of them are round. */
const ROUND: ReadonlySet<IconArt> = new Set(["clock", "radio"]);

const drawn = new Map<IconArt, Promise<string>>();

export function drawIcon(art: IconArt): Promise<string> {
  let icon = drawn.get(art);
  if (!icon) {
    icon = paint(art);
    drawn.set(art, icon);
  }
  return icon;
}

async function paint(art: IconArt): Promise<string> {
  const canvas = new OffscreenCanvas(SIZE, SIZE);
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("no 2d context");
  const [top, bottom, ink, mark] = ART[art];
  ctx.scale(SIZE / 100, SIZE / 100);
  const ground = ctx.createLinearGradient(0, 0, 0, 100);
  ground.addColorStop(0, top);
  ground.addColorStop(1, bottom);
  ctx.fillStyle = ground;
  box(ctx, 0, 0, 100, 100, ROUND.has(art) ? 50 : 24);
  ctx.fillStyle = ink;
  ctx.strokeStyle = ink;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  mark(ctx);
  const blob = await canvas.convertToBlob({ type: "image/png" });
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });
}
