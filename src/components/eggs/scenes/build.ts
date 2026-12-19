/**
 * Build number: a boot log scrolls past fast, slows, and the characters that
 * lie on the EmuFleet mark freeze in place while the rest fade, until the
 * mark stands drawn in frozen log text with a clean outline.
 */

import {
  CELL_ASPECT,
  clamp,
  Grid,
  hash,
  type SceneDef,
  seconds,
  smoothstep,
  TONE,
} from "./kit.ts";
import { edgeChar, MARK_RATIO, markMask, maskAt } from "./mark.ts";

const LINES: readonly [string, string, string][] = [
  ["I", "init", "starting service 'adbd'..."],
  ["I", "Zygote", "Preloading classes..."],
  ["I", "SystemServer", "Entered the Android system server!"],
  ["D", "PackageManager", "Scanning /system/priv-app"],
  ["I", "ActivityManager", "Start proc 1734:com.android.systemui/u0a54"],
  [
    "W",
    "Choreographer",
    "Skipped 31 frames! The application may be doing too much work.",
  ],
  ["D", "SurfaceFlinger", "Display 0 HWC layers: 3"],
  ["V", "WindowManager", "Changing focus from null to Window{42b1 StatusBar}"],
  [
    "I",
    "art",
    "Background concurrent copying GC freed 2134(98KB) AllocSpace objects",
  ],
  [
    "I",
    "ConnectivityService",
    "NetworkAgentInfo [WIFI () - 100] validation passed",
  ],
  ["D", "BatteryService", "level:100 scale:100 status:2 health:2"],
  ["I", "adbd", "adbd started"],
  ["E", "BootReceiver", "Copying /proc/last_kmsg to DropBox"],
  ["I", "Settings", "Build number tapped"],
  ["D", "InputDispatcher", "Delivering touch to Window{7f3 Settings}"],
  ["I", "fleet", "fleet command: on"],
  ["V", "AudioFlinger", "loadHwModule() Loaded primary audio interface"],
  [
    "W",
    "ActivityTaskManager",
    "Slow operation: 112ms so far, now at startProcess",
  ],
  ["I", "WindowManager", "Displayed com.android.settings/.Settings: +412ms"],
  ["D", "Vold", "Volume emulated:0 state changed to mounted"],
];

const LEVEL_TONE: Record<string, number> = {
  E: TONE.signal,
  W: TONE.ink,
  I: TONE.muted,
  D: TONE.faint,
  V: TONE.dim,
};

const FILL = "0123456789abcdefADBlogcat:/.=";

function logLine(index: number, seed: number): { text: string; level: string } {
  const pick = Math.floor(hash(index, seed, 1) * LINES.length);
  const [level, tag, message] = LINES[pick];
  const ms = index * 37 + Math.floor(hash(index, seed, 2) * 30);
  const sec = 14 + Math.floor(ms / 1000);
  const time = `10-24 20:41:${String(sec % 60).padStart(2, "0")}.${String(ms % 1000).padStart(3, "0")}`;
  const pid = 300 + Math.floor(hash(index, seed, 3) * 1700);
  const tid = pid + Math.floor(hash(index, seed, 4) * 40);
  return {
    text: `${time} ${String(pid).padStart(5)} ${String(tid).padStart(5)} ${level} ${tag}: ${message}`,
    level,
  };
}

/** Lines scrolled by time `t`: fast, then braking to a stop. */
function scrolled(t: number): number {
  if (t < 2.5) return 20 * t + 8 * t * t;
  const top = 20 * 2.5 + 8 * 2.5 * 2.5;
  const u = Math.min(t - 2.5, 3);
  return top + 60 * u - 10 * u * u;
}

const LOCK_START = 2.2;
const LOCK_SPAN = 2.8;
const OUTLINE_AT = 5.9;
const WORDMARK = "E M U F L E E T";

export const build: SceneDef = {
  duration: 9000,
  still: 8600,
  create(seed) {
    const lines = new Map<number, { text: string; level: string }>();
    const lineAt = (index: number) => {
      let line = lines.get(index);
      if (!line) {
        line = logLine(index, seed);
        lines.set(index, line);
      }
      return line;
    };
    return (ms, cols, rows) => {
      const grid = new Grid(cols, rows);
      const t = seconds(ms);
      const height = Math.min(
        grid.rows * 0.6,
        (grid.cols * 0.78) / (CELL_ASPECT * MARK_RATIO),
      );
      const mask = markMask(grid.cols / 2, grid.rows * 0.45, height);
      const mcx = mask.x + mask.width / 2;
      const mcy = mask.y + mask.height / 2;
      const reach = Math.hypot(mask.width / 2, (mask.height / 2) * CELL_ASPECT);

      const at = (time: number, x: number, y: number) => {
        const line = lineAt(Math.floor(scrolled(time)) + y);
        return { char: line.text[x] ?? " ", level: line.level };
      };

      for (let y = 0; y < grid.rows; y += 1) {
        for (let x = 0; x < grid.cols; x += 1) {
          const onMark = maskAt(mask, x, y);
          if (onMark) {
            const dist =
              Math.hypot(x - mcx, (y - mcy) * CELL_ASPECT) / Math.max(reach, 1);
            const lock =
              LOCK_START +
              LOCK_SPAN * clamp(0.55 * dist + 0.45 * hash(x, y, seed));
            if (t >= lock) {
              const frozen = at(lock, x, y);
              let char = frozen?.char ?? " ";
              if (char === " ") {
                char = FILL[Math.floor(hash(x, y, seed + 7) * FILL.length)];
              }
              const edge = t >= OUTLINE_AT ? edgeChar(mask, x, y) : null;
              const sweep = OUTLINE_AT + ((y - mask.y) / mask.height) * 0.6;
              const flash = t - lock < 0.14;
              if (edge && t >= sweep) {
                grid.set(x, y, edge, TONE.signal);
              } else {
                grid.set(x, y, char, flash ? TONE.signal : TONE.ink);
              }
              continue;
            }
          }
          // Off the mark a cell fades out; on it, the log runs until it locks.
          const fade = onMark
            ? Number.POSITIVE_INFINITY
            : 2.6 + 3 * hash(x, y, seed + 3);
          if (t >= fade + 0.35) continue;
          const live = at(Math.min(t, fade), x, y);
          if (!live) continue;
          const tone =
            t >= fade ? TONE.dim : (LEVEL_TONE[live.level] ?? TONE.muted);
          grid.set(x, y, live.char, tone);
        }
      }

      // A light passes over the finished mark once.
      const glint = smoothstep(6.6, 8.2, t);
      if (glint > 0 && glint < 1) {
        const across = mask.width + mask.height * CELL_ASPECT;
        const front = glint * across * 1.2 - across * 0.1;
        for (let y = mask.y; y < mask.y + mask.height; y += 1) {
          for (let x = mask.x; x < mask.x + mask.width; x += 1) {
            const d = x - mask.x + (y - mask.y) * CELL_ASPECT - front;
            if (Math.abs(d) < 2.5 && maskAt(mask, x, y)) {
              grid.set(x, y, grid.char(x, y), TONE.signal);
            }
          }
        }
      }

      const typed = Math.floor((t - 6.4) / 0.07);
      if (typed > 0) {
        const word = WORDMARK.slice(0, Math.min(typed, WORDMARK.length));
        const wx = Math.floor(grid.cols / 2 - WORDMARK.length / 2);
        const wy = Math.min(mask.y + mask.height + 2, grid.rows - 1);
        grid.write(wx, wy, word, TONE.signal);
      }
      return grid.frame();
    };
  },
};
