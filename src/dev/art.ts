/**
 * Android screen art for the dev harness. Drawn on a canvas, original work:
 * gradients, a clock and generic app shapes. No real product, logo or icon.
 */

export type ArtKind =
  "home" | "music" | "weather" | "inbox" | "tablet" | "fold" | "photos";

type Ctx = OffscreenCanvasRenderingContext2D;

const SANS =
  'system-ui, -apple-system, "Segoe UI", Roboto, Helvetica, Arial, sans-serif';

function font(ctx: Ctx, weight: number, size: number) {
  ctx.font = `${weight} ${Math.round(size)}px ${SANS}`;
}

function roundRect(
  ctx: Ctx,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
) {
  ctx.beginPath();
  ctx.roundRect(x, y, w, h, r);
}

/** A soft mesh: a base gradient with three blurred colour fields. */
function mesh(
  ctx: Ctx,
  w: number,
  h: number,
  base: [string, string],
  blobs: [number, number, number, string][],
) {
  const g = ctx.createLinearGradient(0, 0, w * 0.4, h);
  g.addColorStop(0, base[0]);
  g.addColorStop(1, base[1]);
  ctx.fillStyle = g;
  ctx.fillRect(0, 0, w, h);
  for (const [x, y, r, color] of blobs) {
    const radial = ctx.createRadialGradient(
      x * w,
      y * h,
      0,
      x * w,
      y * h,
      r * w,
    );
    radial.addColorStop(0, color);
    radial.addColorStop(1, "rgba(0,0,0,0)");
    ctx.fillStyle = radial;
    ctx.fillRect(0, 0, w, h);
  }
}

/** The Android status bar: time at left, signal, wifi and battery at right. */
function statusBar(ctx: Ctx, w: number, s: number, ink: string, time: string) {
  ctx.fillStyle = ink;
  font(ctx, 600, 15 * s);
  ctx.textBaseline = "middle";
  ctx.textAlign = "left";
  ctx.fillText(time, 26 * s, 24 * s);
  const right = w - 26 * s;
  // Battery.
  roundRect(ctx, right - 22 * s, 17 * s, 20 * s, 12 * s, 3 * s);
  ctx.strokeStyle = ink;
  ctx.lineWidth = 1.4 * s;
  ctx.stroke();
  roundRect(ctx, right - 20 * s, 19 * s, 13 * s, 8 * s, 1.5 * s);
  ctx.fill();
  // Wifi: three arcs.
  const wx = right - 42 * s;
  for (let i = 0; i < 3; i += 1) {
    ctx.beginPath();
    ctx.arc(wx, 30 * s, (4 + i * 4) * s, Math.PI * 1.25, Math.PI * 1.75);
    ctx.stroke();
  }
  // Signal: four bars.
  for (let i = 0; i < 4; i += 1) {
    const bh = (4 + i * 3) * s;
    ctx.fillRect(right - 74 * s + i * 5 * s, 30 * s - bh, 3 * s, bh);
  }
}

function navHandle(ctx: Ctx, w: number, h: number, s: number, ink: string) {
  ctx.fillStyle = ink;
  roundRect(ctx, w / 2 - 54 * s, h - 14 * s, 108 * s, 5 * s, 3 * s);
  ctx.fill();
}

const ICONS: [
  string,
  string,
  (ctx: Ctx, x: number, y: number, r: number) => void,
][] = [
  [
    "#ff7a59",
    "#ffb36b",
    (ctx, x, y, r) => {
      ctx.beginPath();
      ctx.arc(x, y, r * 0.42, 0, Math.PI * 2);
      ctx.fill();
    },
  ],
  [
    "#5b7cfa",
    "#8fb0ff",
    (ctx, x, y, r) => {
      ctx.beginPath();
      ctx.moveTo(x - r * 0.4, y + r * 0.34);
      ctx.lineTo(x, y - r * 0.42);
      ctx.lineTo(x + r * 0.4, y + r * 0.34);
      ctx.closePath();
      ctx.fill();
    },
  ],
  [
    "#1fbf8f",
    "#7be3b9",
    (ctx, x, y, r) => {
      roundRect(ctx, x - r * 0.36, y - r * 0.36, r * 0.72, r * 0.72, r * 0.16);
      ctx.fill();
    },
  ],
  [
    "#b45cf0",
    "#e29bff",
    (ctx, x, y, r) => {
      ctx.lineWidth = r * 0.16;
      ctx.lineCap = "round";
      ctx.beginPath();
      ctx.moveTo(x - r * 0.42, y);
      ctx.quadraticCurveTo(x - r * 0.2, y - r * 0.4, x, y);
      ctx.quadraticCurveTo(x + r * 0.2, y + r * 0.4, x + r * 0.42, y);
      ctx.stroke();
    },
  ],
  [
    "#f2b705",
    "#ffd96a",
    (ctx, x, y, r) => {
      ctx.beginPath();
      for (let i = 0; i < 5; i += 1) {
        const a = -Math.PI / 2 + (i * Math.PI * 2) / 5;
        const b = a + Math.PI / 5;
        ctx.lineTo(x + Math.cos(a) * r * 0.44, y + Math.sin(a) * r * 0.44);
        ctx.lineTo(x + Math.cos(b) * r * 0.2, y + Math.sin(b) * r * 0.2);
      }
      ctx.closePath();
      ctx.fill();
    },
  ],
  [
    "#ef476f",
    "#ff8fab",
    (ctx, x, y, r) => {
      ctx.beginPath();
      ctx.arc(x - r * 0.15, y - r * 0.08, r * 0.2, Math.PI, 0);
      ctx.arc(x + r * 0.15, y - r * 0.08, r * 0.2, Math.PI, 0);
      ctx.lineTo(x, y + r * 0.36);
      ctx.closePath();
      ctx.fill();
    },
  ],
  [
    "#14a5c9",
    "#6fd6ef",
    (ctx, x, y, r) => {
      ctx.lineWidth = r * 0.14;
      ctx.beginPath();
      ctx.arc(x, y, r * 0.34, 0, Math.PI * 2);
      ctx.stroke();
      ctx.beginPath();
      ctx.moveTo(x, y);
      ctx.lineTo(x, y - r * 0.24);
      ctx.moveTo(x, y);
      ctx.lineTo(x + r * 0.18, y + r * 0.1);
      ctx.stroke();
    },
  ],
  [
    "#3d4b6b",
    "#6c7fa8",
    (ctx, x, y, r) => {
      for (let i = 0; i < 3; i += 1) {
        roundRect(
          ctx,
          x - r * 0.38,
          y - r * 0.3 + i * r * 0.26,
          r * 0.76,
          r * 0.12,
          r * 0.06,
        );
        ctx.fill();
      }
    },
  ],
];

function icon(ctx: Ctx, index: number, x: number, y: number, size: number) {
  const [a, b, glyph] = ICONS[index % ICONS.length];
  const g = ctx.createLinearGradient(x, y, x + size, y + size);
  g.addColorStop(0, b);
  g.addColorStop(1, a);
  ctx.fillStyle = g;
  roundRect(ctx, x, y, size, size, size * 0.3);
  ctx.fill();
  ctx.fillStyle = "#ffffff";
  ctx.strokeStyle = "#ffffff";
  glyph(ctx, x + size / 2, y + size / 2, size / 2);
}

function home(ctx: Ctx, w: number, h: number, time: string) {
  const s = w / 412;
  mesh(
    ctx,
    w,
    h,
    ["#1b1446", "#0b2a4a"],
    [
      [0.15, 0.2, 0.9, "rgba(255,111,97,0.75)"],
      [0.95, 0.45, 0.8, "rgba(126,87,255,0.7)"],
      [0.4, 0.95, 0.9, "rgba(0,196,180,0.55)"],
    ],
  );
  statusBar(ctx, w, s, "#ffffff", time);
  ctx.fillStyle = "#ffffff";
  ctx.textAlign = "left";
  ctx.textBaseline = "alphabetic";
  font(ctx, 300, 112 * s);
  ctx.fillText(time, 28 * s, 210 * s);
  font(ctx, 500, 18 * s);
  ctx.fillText("Saturday, 19 December", 32 * s, 246 * s);
  font(ctx, 400, 16 * s);
  ctx.globalAlpha = 0.85;
  ctx.fillText("18° · Clear tonight", 32 * s, 274 * s);
  ctx.globalAlpha = 1;

  // App grid: two rows of four, then the dock.
  const size = 64 * s;
  const gap = (w - 4 * size) / 5;
  for (let row = 0; row < 2; row += 1) {
    for (let col = 0; col < 4; col += 1) {
      const x = gap + col * (size + gap);
      const y = h - 330 * s + row * 104 * s;
      icon(ctx, row * 4 + col, x, y, size);
      ctx.fillStyle = "rgba(255,255,255,0.92)";
      font(ctx, 500, 12 * s);
      ctx.textAlign = "center";
      const names = [
        "Camera",
        "Maps",
        "Notes",
        "Music",
        "Photos",
        "Health",
        "Clock",
        "Files",
      ];
      ctx.fillText(names[row * 4 + col], x + size / 2, y + size + 18 * s);
    }
  }
  // Search pill.
  ctx.fillStyle = "rgba(255,255,255,0.22)";
  roundRect(ctx, 22 * s, h - 102 * s, w - 44 * s, 56 * s, 28 * s);
  ctx.fill();
  ctx.fillStyle = "rgba(255,255,255,0.9)";
  ctx.lineWidth = 2.4 * s;
  ctx.strokeStyle = "rgba(255,255,255,0.9)";
  ctx.beginPath();
  ctx.arc(52 * s, h - 76 * s, 9 * s, 0, Math.PI * 2);
  ctx.stroke();
  ctx.beginPath();
  ctx.moveTo(59 * s, h - 69 * s);
  ctx.lineTo(66 * s, h - 62 * s);
  ctx.stroke();
  font(ctx, 400, 17 * s);
  ctx.textAlign = "left";
  ctx.fillText("Search", 80 * s, h - 70 * s);
  navHandle(ctx, w, h, s, "rgba(255,255,255,0.85)");
}

function music(ctx: Ctx, w: number, h: number, time: string) {
  const s = w / 412;
  ctx.fillStyle = "#120d1c";
  ctx.fillRect(0, 0, w, h);
  mesh(
    ctx,
    w,
    h * 0.7,
    ["#2a1238", "#120d1c"],
    [
      [0.2, 0.3, 0.8, "rgba(255,72,120,0.55)"],
      [0.85, 0.5, 0.7, "rgba(255,170,60,0.45)"],
    ],
  );
  statusBar(ctx, w, s, "#ffffff", time);
  // Album art.
  const art = w - 72 * s;
  const ax = 36 * s;
  const ay = 120 * s;
  ctx.save();
  roundRect(ctx, ax, ay, art, art, 28 * s);
  ctx.clip();
  const g = ctx.createLinearGradient(ax, ay, ax + art, ay + art);
  g.addColorStop(0, "#ff4f8b");
  g.addColorStop(0.5, "#ff9f43");
  g.addColorStop(1, "#ffd166");
  ctx.fillStyle = g;
  ctx.fillRect(ax, ay, art, art);
  ctx.fillStyle = "rgba(40,10,60,0.85)";
  ctx.beginPath();
  ctx.arc(ax + art * 0.5, ay + art * 1.02, art * 0.62, Math.PI, 0);
  ctx.fill();
  ctx.fillStyle = "rgba(255,255,255,0.9)";
  ctx.beginPath();
  ctx.arc(ax + art * 0.68, ay + art * 0.3, art * 0.12, 0, Math.PI * 2);
  ctx.fill();
  for (let i = 0; i < 6; i += 1) {
    ctx.fillStyle = `rgba(40,10,60,${0.18 + i * 0.05})`;
    ctx.fillRect(ax, ay + art * (0.48 + i * 0.035), art, art * 0.012);
  }
  ctx.restore();

  ctx.fillStyle = "#ffffff";
  ctx.textAlign = "left";
  font(ctx, 700, 26 * s);
  ctx.fillText("Night Drive", 36 * s, ay + art + 56 * s);
  font(ctx, 400, 17 * s);
  ctx.fillStyle = "rgba(255,255,255,0.7)";
  ctx.fillText("Atlas Avenue", 36 * s, ay + art + 84 * s);

  // Scrubber.
  const by = ay + art + 122 * s;
  ctx.fillStyle = "rgba(255,255,255,0.2)";
  roundRect(ctx, 36 * s, by, w - 72 * s, 5 * s, 3 * s);
  ctx.fill();
  ctx.fillStyle = "#ffffff";
  roundRect(ctx, 36 * s, by, (w - 72 * s) * 0.38, 5 * s, 3 * s);
  ctx.fill();
  ctx.beginPath();
  ctx.arc(36 * s + (w - 72 * s) * 0.38, by + 2.5 * s, 8 * s, 0, Math.PI * 2);
  ctx.fill();
  font(ctx, 500, 13 * s);
  ctx.fillStyle = "rgba(255,255,255,0.6)";
  ctx.fillText("1:24", 36 * s, by + 30 * s);
  ctx.textAlign = "right";
  ctx.fillText("3:41", w - 36 * s, by + 30 * s);

  // Controls.
  const cy = by + 96 * s;
  ctx.fillStyle = "#ffffff";
  ctx.beginPath();
  ctx.arc(w / 2, cy, 38 * s, 0, Math.PI * 2);
  ctx.fill();
  ctx.fillStyle = "#120d1c";
  ctx.fillRect(w / 2 - 12 * s, cy - 14 * s, 8 * s, 28 * s);
  ctx.fillRect(w / 2 + 4 * s, cy - 14 * s, 8 * s, 28 * s);
  ctx.fillStyle = "#ffffff";
  for (const dir of [-1, 1]) {
    const x = w / 2 + dir * 104 * s;
    ctx.beginPath();
    ctx.moveTo(x + dir * 12 * s, cy);
    ctx.lineTo(x - dir * 8 * s, cy - 13 * s);
    ctx.lineTo(x - dir * 8 * s, cy + 13 * s);
    ctx.closePath();
    ctx.fill();
    ctx.fillRect(
      x + dir * 12 * s - (dir > 0 ? 0 : 3 * s),
      cy - 13 * s,
      3 * s,
      26 * s,
    );
  }
  navHandle(ctx, w, h, s, "rgba(255,255,255,0.7)");
}

function weather(ctx: Ctx, w: number, h: number, time: string) {
  const s = w / 412;
  mesh(
    ctx,
    w,
    h,
    ["#3a8dde", "#9fd3ff"],
    [
      [0.8, 0.12, 0.6, "rgba(255,226,150,0.85)"],
      [0.1, 0.9, 0.9, "rgba(255,255,255,0.35)"],
    ],
  );
  statusBar(ctx, w, s, "#ffffff", time);
  // Sun.
  ctx.fillStyle = "#fff3c4";
  ctx.beginPath();
  ctx.arc(w * 0.78, 150 * s, 44 * s, 0, Math.PI * 2);
  ctx.fill();
  // Cloud.
  ctx.fillStyle = "rgba(255,255,255,0.95)";
  ctx.beginPath();
  ctx.arc(w * 0.62, 190 * s, 30 * s, 0, Math.PI * 2);
  ctx.arc(w * 0.7, 172 * s, 38 * s, 0, Math.PI * 2);
  ctx.arc(w * 0.8, 194 * s, 28 * s, 0, Math.PI * 2);
  ctx.fill();
  ctx.fillRect(w * 0.62, 190 * s, w * 0.18, 32 * s);

  ctx.fillStyle = "#ffffff";
  ctx.textAlign = "left";
  font(ctx, 500, 22 * s);
  ctx.fillText("Lisbon", 32 * s, 112 * s);
  font(ctx, 200, 120 * s);
  ctx.fillText("21°", 24 * s, 238 * s);
  font(ctx, 500, 18 * s);
  ctx.fillText("Mostly sunny · H 23° L 14°", 32 * s, 300 * s);

  // Hourly card.
  ctx.fillStyle = "rgba(255,255,255,0.24)";
  roundRect(ctx, 20 * s, 350 * s, w - 40 * s, 150 * s, 28 * s);
  ctx.fill();
  const hours = ["Now", "11", "12", "13", "14", "15"];
  const temps = [21, 22, 23, 23, 22, 21];
  hours.forEach((hour, i) => {
    const x = 50 * s + i * ((w - 100 * s) / 5);
    ctx.textAlign = "center";
    ctx.fillStyle = "#ffffff";
    font(ctx, 600, 14 * s);
    ctx.fillText(hour, x, 386 * s);
    ctx.fillStyle = i < 3 ? "#fff3c4" : "rgba(255,255,255,0.95)";
    ctx.beginPath();
    ctx.arc(x, 424 * s, 12 * s, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = "#ffffff";
    font(ctx, 500, 16 * s);
    ctx.fillText(`${temps[i]}°`, x, 474 * s);
  });

  // Week list.
  const days = ["Sun", "Mon", "Tue", "Wed", "Thu"];
  ctx.fillStyle = "rgba(255,255,255,0.24)";
  roundRect(ctx, 20 * s, 520 * s, w - 40 * s, h - 600 * s, 28 * s);
  ctx.fill();
  days.forEach((day, i) => {
    const y = 566 * s + i * 52 * s;
    if (y > h - 100 * s) return;
    ctx.fillStyle = "#ffffff";
    ctx.textAlign = "left";
    font(ctx, 600, 16 * s);
    ctx.fillText(day, 44 * s, y);
    ctx.fillStyle = "rgba(255,255,255,0.35)";
    roundRect(ctx, 140 * s, y - 8 * s, w - 240 * s, 6 * s, 3 * s);
    ctx.fill();
    const g = ctx.createLinearGradient(140 * s, 0, w - 100 * s, 0);
    g.addColorStop(0, "#9ff0d0");
    g.addColorStop(1, "#ffd27a");
    ctx.fillStyle = g;
    roundRect(
      ctx,
      (150 + i * 8) * s,
      y - 8 * s,
      (w - 300 * s) * 0.7,
      6 * s,
      3 * s,
    );
    ctx.fill();
    ctx.fillStyle = "#ffffff";
    ctx.textAlign = "right";
    font(ctx, 500, 16 * s);
    ctx.fillText(`${22 - (i % 3)}°`, w - 44 * s, y);
  });
  navHandle(ctx, w, h, s, "rgba(255,255,255,0.85)");
}

const PEOPLE: [string, string, string][] = [
  ["Maya Okafor", "Build 412 passed on all devices", "#ff7a59"],
  ["Release Bot", "Staging is ready for checkout tests", "#5b7cfa"],
  ["Jonas Berg", "Can you check the tablet layout?", "#1fbf8f"],
  ["Priya Natarajan", "New screenshots for the store page", "#b45cf0"],
  ["Leo Martins", "Fold posture looks right now", "#f2b705"],
  ["Design Review", "Thursday 14:00 · Room 3", "#ef476f"],
  ["Ana Ruiz", "Thanks! Merging after lunch", "#14a5c9"],
  ["QA Nightly", "38 tests, 0 failures", "#3d4b6b"],
];

function inbox(
  ctx: Ctx,
  x0: number,
  y0: number,
  w: number,
  h: number,
  s: number,
  rows = PEOPLE.length,
) {
  ctx.fillStyle = "#f6f7fb";
  ctx.fillRect(x0, y0, w, h);
  ctx.fillStyle = "#11131a";
  ctx.textAlign = "left";
  font(ctx, 700, 30 * s);
  ctx.fillText("Inbox", x0 + 24 * s, y0 + 96 * s);
  ctx.fillStyle = "#e7e9f2";
  roundRect(ctx, x0 + 20 * s, y0 + 116 * s, w - 40 * s, 48 * s, 24 * s);
  ctx.fill();
  ctx.fillStyle = "#7a8094";
  font(ctx, 400, 16 * s);
  ctx.fillText("Search mail", x0 + 44 * s, y0 + 146 * s);
  PEOPLE.slice(0, rows).forEach(([name, line, color], i) => {
    const y = y0 + 190 * s + i * 78 * s;
    if (y > y0 + h - 60 * s) return;
    ctx.fillStyle = color;
    ctx.beginPath();
    ctx.arc(x0 + 46 * s, y + 26 * s, 22 * s, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = "#ffffff";
    ctx.textAlign = "center";
    font(ctx, 600, 18 * s);
    ctx.fillText(name[0], x0 + 46 * s, y + 33 * s);
    ctx.textAlign = "left";
    ctx.fillStyle = "#11131a";
    font(ctx, i < 3 ? 700 : 500, 16 * s);
    ctx.fillText(name, x0 + 82 * s, y + 20 * s);
    ctx.fillStyle = "#5f6577";
    font(ctx, 400, 14 * s);
    ctx.fillText(line, x0 + 82 * s, y + 44 * s);
    ctx.textAlign = "right";
    font(ctx, 500, 12 * s);
    ctx.fillText(
      `${9 + i}:${(12 + i * 7) % 60}`.replace(/:(\d)$/, ":0$1"),
      x0 + w - 24 * s,
      y + 20 * s,
    );
  });
  // Compose button.
  ctx.fillStyle = "#c9d6ff";
  roundRect(ctx, x0 + w - 160 * s, y0 + h - 120 * s, 136 * s, 60 * s, 20 * s);
  ctx.fill();
  ctx.fillStyle = "#1d2a5c";
  ctx.textAlign = "center";
  font(ctx, 600, 16 * s);
  ctx.fillText("Compose", x0 + w - 92 * s, y0 + h - 84 * s);
}

function inboxScreen(ctx: Ctx, w: number, h: number, time: string) {
  const s = w / 412;
  inbox(ctx, 0, 0, w, h, s);
  statusBar(ctx, w, s, "#11131a", time);
  navHandle(ctx, w, h, s, "rgba(0,0,0,0.6)");
}

function photos(
  ctx: Ctx,
  x0: number,
  y0: number,
  w: number,
  h: number,
  s: number,
) {
  ctx.fillStyle = "#0e0f13";
  ctx.fillRect(x0, y0, w, h);
  ctx.fillStyle = "#ffffff";
  ctx.textAlign = "left";
  font(ctx, 700, 28 * s);
  ctx.fillText("Photos", x0 + 24 * s, y0 + 92 * s);
  const palette: [string, string][] = [
    ["#ff9a8b", "#ff6a88"],
    ["#4facfe", "#00f2fe"],
    ["#43e97b", "#38f9d7"],
    ["#fa709a", "#fee140"],
    ["#a18cd1", "#fbc2eb"],
    ["#f6d365", "#fda085"],
    ["#5ee7df", "#b490ca"],
    ["#c3cfe2", "#7f8fa6"],
    ["#ff758c", "#ff7eb3"],
  ];
  const cols = w > h ? 5 : 3;
  const gap = 6 * s;
  const size = (w - 32 * s - gap * (cols - 1)) / cols;
  let i = 0;
  for (let y = y0 + 120 * s; y < y0 + h - 40 * s; y += size + gap) {
    for (let c = 0; c < cols; c += 1) {
      const [a, b] = palette[i % palette.length];
      const x = x0 + 16 * s + c * (size + gap);
      const g = ctx.createLinearGradient(x, y, x + size, y + size);
      g.addColorStop(0, a);
      g.addColorStop(1, b);
      ctx.fillStyle = g;
      roundRect(ctx, x, y, size, size, 10 * s);
      ctx.fill();
      // A horizon and a sun, so each tile reads as a picture.
      ctx.fillStyle = "rgba(255,255,255,0.35)";
      ctx.beginPath();
      ctx.arc(x + size * 0.7, y + size * 0.35, size * 0.1, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = "rgba(0,0,0,0.18)";
      ctx.beginPath();
      ctx.moveTo(x, y + size);
      ctx.lineTo(x, y + size * 0.72);
      ctx.quadraticCurveTo(
        x + size * 0.4,
        y + size * 0.5,
        x + size,
        y + size * 0.78,
      );
      ctx.lineTo(x + size, y + size);
      ctx.closePath();
      ctx.fill();
      i += 1;
    }
  }
}

function photosScreen(ctx: Ctx, w: number, h: number, time: string) {
  const s = w / 412;
  photos(ctx, 0, 0, w, h, s);
  statusBar(ctx, w, s, "#ffffff", time);
  navHandle(ctx, w, h, s, "rgba(255,255,255,0.7)");
}

/** Two panes: the inbox at left, an open message at right. */
function split(ctx: Ctx, w: number, h: number, time: string, ratio: number) {
  const s = Math.min(w, h) / 640;
  const left = Math.round(w * ratio);
  inbox(ctx, 0, 0, left, h, s * 1.3, 8);
  ctx.fillStyle = "#ffffff";
  ctx.fillRect(left, 0, w - left, h);
  const x = left + 36 * s;
  ctx.fillStyle = "#11131a";
  ctx.textAlign = "left";
  font(ctx, 700, 34 * s);
  ctx.fillText("Build 412 passed", x, 120 * s);
  ctx.fillStyle = "#ff7a59";
  ctx.beginPath();
  ctx.arc(x + 26 * s, 176 * s, 26 * s, 0, Math.PI * 2);
  ctx.fill();
  ctx.fillStyle = "#ffffff";
  ctx.textAlign = "center";
  font(ctx, 600, 22 * s);
  ctx.fillText("M", x + 26 * s, 184 * s);
  ctx.textAlign = "left";
  ctx.fillStyle = "#11131a";
  font(ctx, 600, 20 * s);
  ctx.fillText("Maya Okafor", x + 66 * s, 172 * s);
  ctx.fillStyle = "#5f6577";
  font(ctx, 400, 16 * s);
  ctx.fillText("to QA team · 09:12", x + 66 * s, 196 * s);
  const lines = [0.92, 0.86, 0.9, 0.6, 0, 0.88, 0.94, 0.72, 0, 0.82, 0.5];
  lines.forEach((len, i) => {
    if (len === 0) return;
    ctx.fillStyle = "#e3e6ef";
    roundRect(
      ctx,
      x,
      250 * s + i * 30 * s,
      (w - left - 72 * s) * len,
      12 * s,
      6 * s,
    );
    ctx.fill();
  });
  // A chart card.
  const cy = 250 * s + lines.length * 30 * s + 20 * s;
  const cw = w - left - 72 * s;
  const ch = Math.min(220 * s, h - cy - 60 * s);
  if (ch > 60 * s) {
    ctx.fillStyle = "#f3f5fb";
    roundRect(ctx, x, cy, cw, ch, 20 * s);
    ctx.fill();
    const bars = 12;
    for (let i = 0; i < bars; i += 1) {
      const bh = ch * (0.25 + 0.6 * Math.abs(Math.sin(i * 1.7 + 0.4)));
      const g = ctx.createLinearGradient(0, cy + ch - bh, 0, cy + ch);
      g.addColorStop(0, "#5b7cfa");
      g.addColorStop(1, "#8fb0ff");
      ctx.fillStyle = g;
      roundRect(
        ctx,
        x + 20 * s + i * ((cw - 40 * s) / bars),
        cy + ch - 16 * s - bh * 0.8,
        (cw - 40 * s) / bars - 8 * s,
        bh * 0.8,
        6 * s,
      );
      ctx.fill();
    }
  }
  statusBar(ctx, w, s * 1.4, "#11131a", time);
  navHandle(ctx, w, h, s * 1.4, "rgba(0,0,0,0.5)");
}

/**
 * Draw `kind` at `width` x `height` pixels and return it as PNG bytes. The
 * clock reads `time`.
 */
export async function drawScreen(
  kind: ArtKind,
  width: number,
  height: number,
  time = "10:24",
): Promise<Uint8Array> {
  const canvas = new OffscreenCanvas(width, height);
  const ctx = canvas.getContext("2d");
  if (!ctx) return new Uint8Array();
  switch (kind) {
    case "home":
      home(ctx, width, height, time);
      break;
    case "music":
      music(ctx, width, height, time);
      break;
    case "weather":
      weather(ctx, width, height, time);
      break;
    case "inbox":
      inboxScreen(ctx, width, height, time);
      break;
    case "photos":
      photosScreen(ctx, width, height, time);
      break;
    case "tablet":
      split(ctx, width, height, time, 0.36);
      break;
    case "fold":
      split(ctx, width, height, time, 0.46);
      break;
  }
  const blob = await canvas.convertToBlob({ type: "image/png" });
  return new Uint8Array(await blob.arrayBuffer());
}
