"use client";

import { useEffect, useRef } from "react";
import { createPortal } from "react-dom";

import type { PageGlyph } from "@/components/eggs/glyphs";
import type { EggPlay } from "@/components/eggs/player";
import { SCENES } from "@/components/eggs/scene-table";
import {
  GlyphFall,
  GRAVITY_CLEAR,
  GRAVITY_DURATION,
} from "@/components/eggs/scenes/gravity";
import {
  CELL_ASPECT,
  type Frame,
  type SceneFn,
} from "@/components/eggs/scenes/kit";
import { DURATION, EASE } from "@/lib/motion";

const FONT_SIZE = 12;
/** About 30 frames a second. */
const FRAME_MS = 1000 / 30;
/** Input this soon after the start is the end of the trigger, not a close. */
const GUARD_MS = 350;
/** How long the one still frame stays under reduced motion. */
const STILL_MS = 5000;
/** Room for the window controls at the top and the caption at the bottom. */
const TOP = 44;
const BOTTOM = 40;
/** The tokens each tone is drawn in, quietest first. */
const TONES = ["", "--track", "--faint", "--muted", "--ink", "--signal"];

interface Palette {
  ground: string;
  tones: string[];
}

function readPalette(): Palette {
  const style = getComputedStyle(document.documentElement);
  const read = (name: string) => style.getPropertyValue(name).trim();
  return {
    ground: read("--ground") || "#000",
    tones: TONES.map((name) => (name ? read(name) || "#fff" : "")),
  };
}

/** Draw a frame cell by cell, in runs that share a tone. */
function drawFrame(
  ctx: CanvasRenderingContext2D,
  frame: Frame,
  palette: Palette,
  left: number,
  top: number,
  cell: number,
) {
  const lines = frame.text.split("\n");
  const height = cell * CELL_ASPECT;
  for (let tone = 1; tone < palette.tones.length; tone += 1) {
    ctx.fillStyle = palette.tones[tone];
    for (let y = 0; y < frame.rows; y += 1) {
      const line = lines[y] ?? "";
      let x = 0;
      while (x < frame.cols) {
        if (frame.tone[y * frame.cols + x] !== tone) {
          x += 1;
          continue;
        }
        const from = x;
        while (x < frame.cols && frame.tone[y * frame.cols + x] === tone) {
          x += 1;
        }
        ctx.fillText(
          line.slice(from, x),
          left + from * cell,
          top + y * height + height / 2,
        );
      }
    }
  }
}

interface Painter {
  duration: number;
  draw: (ms: number) => void;
}

function gridPainter(
  ctx: CanvasRenderingContext2D,
  scene: SceneFn,
  duration: number,
  size: { width: number; height: number },
  family: string,
): Painter {
  const palette = readPalette();
  ctx.font = `${FONT_SIZE}px ${family}`;
  ctx.textBaseline = "middle";
  const cell = ctx.measureText("MMMMMMMMMM").width / 10 || FONT_SIZE * 0.6;
  return {
    duration,
    draw(ms) {
      const width = size.width;
      const height = size.height - TOP - BOTTOM;
      const cols = Math.floor(width / cell);
      const rows = Math.floor(height / (cell * CELL_ASPECT));
      const frame = scene(ms, cols, rows);
      ctx.fillStyle = palette.ground;
      ctx.fillRect(0, 0, size.width, size.height);
      ctx.font = `${FONT_SIZE}px ${family}`;
      ctx.textBaseline = "middle";
      const left = (width - cols * cell) / 2;
      const top = TOP + (height - rows * cell * CELL_ASPECT) / 2;
      drawFrame(ctx, frame, palette, left, top, cell);
    },
  };
}

function glyphPainter(
  ctx: CanvasRenderingContext2D,
  glyphs: PageGlyph[],
  size: { width: number; height: number },
  seed: number,
  caption: string,
): Painter {
  const palette = readPalette();
  const sans = getComputedStyle(document.body).fontFamily;
  // The collision box is the middle of the line box, where the ink is.
  const inset = (glyph: PageGlyph) => glyph.height * 0.15;
  const fall = new GlyphFall(
    glyphs.map((glyph) => ({
      x: glyph.x,
      y: glyph.y + inset(glyph),
      width: glyph.width,
      height: glyph.height * 0.7,
    })),
    size.width,
    size.height,
    seed,
  );
  // Where the baseline sits in each glyph's line box.
  const baselines = glyphs.map((glyph) => {
    ctx.font = glyph.font;
    const metrics = ctx.measureText(glyph.char);
    const ascent = metrics.fontBoundingBoxAscent ?? glyph.height * 0.8;
    const descent = metrics.fontBoundingBoxDescent ?? glyph.height * 0.2;
    return (glyph.height - ascent - descent) / 2 + ascent;
  });
  return {
    duration: GRAVITY_DURATION,
    draw(ms) {
      ctx.clearRect(0, 0, size.width, size.height);
      // The page fades out under its glyphs, and back in once they are home.
      const enter = Math.min(1, ms / 300);
      const leave = Math.min(1, (GRAVITY_DURATION - ms) / 300);
      ctx.globalAlpha = Math.max(0, Math.min(enter, leave));
      ctx.fillStyle = palette.ground;
      ctx.fillRect(0, 0, size.width, size.height);
      ctx.globalAlpha = 1;
      ctx.textBaseline = "alphabetic";
      const placed = fall.at(ms);
      glyphs.forEach((glyph, index) => {
        const at = placed[index];
        ctx.save();
        ctx.translate(
          at.x + glyph.width / 2,
          at.y - inset(glyph) + glyph.height / 2,
        );
        if (at.angle !== 0) ctx.rotate(at.angle);
        ctx.font = glyph.font;
        ctx.fillStyle = glyph.color;
        ctx.fillText(
          glyph.char,
          -glyph.width / 2,
          baselines[index] - glyph.height / 2,
        );
        ctx.restore();
      });
      // The caption shows in the middle while the screen is clear, so it
      // never sits on top of the page's own text.
      const [from, to] = GRAVITY_CLEAR;
      const shown = Math.min(1, (ms - from) / 300, (to - ms) / 300);
      if (shown > 0) {
        ctx.globalAlpha = shown;
        ctx.font = `12px ${sans}`;
        ctx.textAlign = "center";
        ctx.fillStyle = palette.tones[3];
        ctx.fillText(
          caption,
          size.width / 2,
          size.height * 0.42,
          size.width - 32,
        );
        ctx.textAlign = "start";
        ctx.globalAlpha = 1;
      }
    },
  };
}

/**
 * The egg overlay: a canvas over the whole window that draws one scene at
 * about 30 frames a second. Any key, click or tap closes it, and the input
 * that closes it goes no further. It closes by itself when the scene ends.
 * Under reduced motion it shows one still frame instead.
 */
export function EggOverlay({
  play,
  reduced,
  caption,
  onClose,
}: {
  play: EggPlay;
  reduced: boolean;
  caption: string;
  onClose: () => void;
}) {
  const root = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  // Read when the scene starts; a later change does not restart it.
  const captionRef = useRef(caption);
  captionRef.current = caption;

  useEffect(() => {
    const element = root.current;
    const canvas = canvasRef.current;
    const ctx = canvas?.getContext("2d");
    if (!element || !canvas || !ctx) {
      closeRef.current();
      return;
    }
    const started = performance.now();
    let closing = false;
    let frame = 0;
    let timer = 0;

    const size = { width: 0, height: 0 };
    const fit = () => {
      const ratio = window.devicePixelRatio || 1;
      size.width = element.clientWidth;
      size.height = element.clientHeight;
      canvas.width = Math.round(size.width * ratio);
      canvas.height = Math.round(size.height * ratio);
      ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    };
    fit();

    const family = getComputedStyle(canvas).fontFamily;
    const scene = SCENES[play.id];
    let painter: Painter | null = null;
    if (play.id === "gravity" && play.glyphs) {
      painter = glyphPainter(
        ctx,
        play.glyphs,
        size,
        play.seed,
        captionRef.current,
      );
    } else if (scene) {
      painter = gridPainter(
        ctx,
        scene.create(play.seed),
        scene.duration,
        size,
        family,
      );
    }
    if (!painter) {
      closeRef.current();
      return;
    }
    const paint = painter;

    const finish = () => {
      if (closing) return;
      closing = true;
      cancelAnimationFrame(frame);
      window.clearTimeout(timer);
      if (reduced || play.id === "gravity") {
        closeRef.current();
        return;
      }
      element
        .animate([{ opacity: 1 }, { opacity: 0 }], {
          duration: DURATION.stateOut * 1000,
          easing: `cubic-bezier(${EASE.in.join(", ")})`,
          fill: "forwards",
        })
        .finished.then(
          () => closeRef.current(),
          () => closeRef.current(),
        );
    };

    const fresh = () => performance.now() - started < GUARD_MS;
    const onKey = (event: KeyboardEvent) => {
      if (fresh()) return;
      event.preventDefault();
      event.stopPropagation();
      finish();
    };
    // The click that follows a closing press must not reach the page.
    let swallowUntil = 0;
    const onPointer = (event: PointerEvent) => {
      if (fresh()) return;
      event.preventDefault();
      event.stopPropagation();
      swallowUntil = performance.now() + 800;
      finish();
    };
    const onClick = (event: MouseEvent) => {
      if (performance.now() > swallowUntil && !closing) return;
      event.preventDefault();
      event.stopPropagation();
    };
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("pointerdown", onPointer, true);
    window.addEventListener("click", onClick, true);

    if (reduced) {
      const still =
        play.id === "gravity" ? GRAVITY_DURATION * 0.6 : (scene?.still ?? 0);
      paint.draw(still);
      timer = window.setTimeout(finish, STILL_MS);
    } else {
      let elapsed = 0;
      let last = performance.now();
      let drawn = Number.NEGATIVE_INFINITY;
      const tick = (now: number) => {
        // A hidden window does not move the scene on.
        elapsed += Math.min(now - last, 100);
        last = now;
        if (elapsed >= paint.duration) {
          paint.draw(paint.duration);
          finish();
          return;
        }
        if (elapsed - drawn >= FRAME_MS - 2) {
          paint.draw(elapsed);
          drawn = elapsed;
        }
        frame = requestAnimationFrame(tick);
      };
      paint.draw(0);
      frame = requestAnimationFrame(tick);
    }

    const onResize = () => fit();
    window.addEventListener("resize", onResize);
    return () => {
      closing = true;
      cancelAnimationFrame(frame);
      window.clearTimeout(timer);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("pointerdown", onPointer, true);
      // Leave the click guard for the release that follows a closing press.
      window.setTimeout(
        () => window.removeEventListener("click", onClick, true),
        Math.max(0, swallowUntil - performance.now()),
      );
      window.removeEventListener("resize", onResize);
    };
  }, [play, reduced]);

  const gravity = play.id === "gravity";
  return createPortal(
    <div
      ref={root}
      data-egg-overlay=""
      className="fixed inset-0 z-[99000] cursor-default overflow-hidden select-none"
      style={{ background: gravity ? "transparent" : "var(--ground)" }}
    >
      <canvas
        ref={canvasRef}
        className="font-data absolute inset-0 size-full"
      />
      {gravity ? null : (
        <p
          aria-hidden="true"
          className="text-muted absolute inset-x-0 bottom-3 truncate px-4 text-center text-xs"
        >
          {caption}
        </p>
      )}
    </div>,
    document.body,
  );
}
