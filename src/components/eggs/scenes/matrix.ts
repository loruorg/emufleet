/**
 * adb shell: a shell prompt opens, and adb and logcat words rain down the
 * screen in columns. Each drop has a bright head and a trail that fades
 * through the tone ramp; slow columns sit further back and stay dimmer.
 * Near the end no new drops start, the rain drains, and the shell exits.
 */

import { Grid, hash, type SceneDef, seconds, TONE } from "./kit.ts";

const TOKENS = [
  "adb",
  "shell",
  "logcat",
  "-v",
  "brief",
  "getprop",
  "ro.build.version.sdk",
  "pm",
  "list",
  "packages",
  "am",
  "start",
  "-W",
  "dumpsys",
  "battery",
  "wm",
  "size",
  "input",
  "tap",
  "settings",
  "get",
  "global",
  "I/Zygote",
  "W/ActivityManager",
  "E/AndroidRuntime",
  "D/SurfaceFlinger",
  "V/WindowManager",
  "0x7f0a",
  "uid=2000",
  "ls",
  "/system/bin",
  "cmd",
  "svc",
  "wifi",
  "enable",
  "reboot",
  "screencap",
  "-p",
  "monkey",
  "logd",
  "binder",
  "|",
  ">",
  "&&",
];

const STREAM = TOKENS.join(" ");
const GLITCH = "0123456789abcdef/.:=-_<>|";
const PROMPT = "$ adb shell";
const HOST = "emu:/ $ ";
const RAIN_FROM = 0.9;
const LAST_DROP = 6.8;
const EXIT_AT = 9.4;

interface Drop {
  speed: number;
  length: number;
  period: number;
  delay: number;
  offset: number;
  far: boolean;
}

function dropFor(
  column: number,
  lane: number,
  rows: number,
  seed: number,
): Drop {
  const far = hash(column, lane, seed) < 0.38;
  // Speeds scale with the screen so a drop crosses it in one to five seconds.
  const pace = Math.max(rows, 12);
  const speed = far
    ? pace * (0.3 + 0.25 * hash(column, lane, seed + 1))
    : pace * (0.55 + 0.6 * hash(column, lane, seed + 1));
  const length = Math.max(
    4,
    Math.round(rows * (0.25 + 0.5 * hash(column, lane, seed + 2))),
  );
  const gap = 0.5 + 2.4 * hash(column, lane, seed + 3);
  return {
    speed,
    length,
    period: (rows + length) / speed + gap,
    delay: RAIN_FROM + 1.4 * hash(column, lane, seed + 4) + lane * 2.1,
    offset: Math.floor(hash(column, lane, seed + 5) * STREAM.length),
    far,
  };
}

const RAMP = [
  TONE.signal,
  TONE.ink,
  TONE.ink,
  TONE.muted,
  TONE.faint,
  TONE.dim,
];

export const matrix: SceneDef = {
  duration: 10_600,
  still: 4200,
  create(seed) {
    return (ms, cols, rows) => {
      const grid = new Grid(cols, rows);
      const t = seconds(ms);
      const top = Math.min(2, grid.rows);
      const span = grid.rows - top;

      for (let x = 0; x < grid.cols; x += 1) {
        for (let lane = 0; lane < 2; lane += 1) {
          const drop = dropFor(x, lane, span, seed);
          const since = t - drop.delay;
          if (since < 0) continue;
          const cycle = Math.floor(since / drop.period);
          // No drop starts after the last call; those in flight finish.
          if (drop.delay + cycle * drop.period > LAST_DROP) continue;
          const head = (since - cycle * drop.period) * drop.speed;
          const from = Math.max(0, Math.floor(head - drop.length));
          const to = Math.min(span - 1, Math.floor(head));
          for (let y = from; y <= to; y += 1) {
            const behind = head - y;
            const fade = behind / drop.length;
            let level = Math.min(
              RAMP.length - 1,
              Math.floor(fade * (RAMP.length - 1)) + (behind < 1 ? 0 : 1),
            );
            if (drop.far) level = Math.min(RAMP.length - 1, level + 1);
            const index = (drop.offset + cycle * 7 + y) % STREAM.length;
            let char = STREAM[index];
            const flicker = Math.floor(t * 9);
            if (behind < 1 || hash(x, y, flicker + seed) < 0.035) {
              char = GLITCH[Math.floor(hash(x, y, flicker) * GLITCH.length)];
            }
            if (char === " ") char = behind < 1 ? "_" : ".";
            const existing = grid.toneAt(x, y + top);
            if (RAMP[level] >= existing)
              grid.set(x, y + top, char, RAMP[level]);
          }
        }
      }

      // The shell itself, typed in before the rain and left at the end.
      const typed = Math.floor(t / 0.05);
      grid.write(
        0,
        0,
        PROMPT.slice(0, Math.min(typed, PROMPT.length)),
        TONE.ink,
      );
      if (t >= 0.7 && grid.rows > 1) {
        const exit =
          t >= EXIT_AT ? "exit".slice(0, Math.floor((t - EXIT_AT) / 0.09)) : "";
        grid.write(0, 1, HOST + exit, TONE.ink);
        const cursor = Math.floor(t * 2.5) % 2 === 0;
        if (cursor) grid.set(HOST.length + exit.length, 1, "_", TONE.signal);
      }
      return grid.frame();
    };
  },
};
