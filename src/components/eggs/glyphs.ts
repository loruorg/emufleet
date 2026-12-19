"use client";

/**
 * Read every visible character on the page with its box, font and colour,
 * for glyph gravity. Text that is clipped by a scroll area or hidden is left
 * out. Only positions and styles are read; nothing leaves the page.
 */

export interface PageGlyph {
  char: string;
  x: number;
  y: number;
  width: number;
  height: number;
  font: string;
  color: string;
}

const LIMIT = 1800;

interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

function clipOf(element: Element, cache: Map<Element, Box>): Box {
  const cached = cache.get(element);
  if (cached) return cached;
  const parent = element.parentElement;
  let box: Box = parent
    ? clipOf(parent, cache)
    : { left: 0, top: 0, right: window.innerWidth, bottom: window.innerHeight };
  const style = getComputedStyle(element);
  if (style.overflowX !== "visible" || style.overflowY !== "visible") {
    const rect = element.getBoundingClientRect();
    box = {
      left: Math.max(box.left, rect.left),
      top: Math.max(box.top, rect.top),
      right: Math.min(box.right, rect.right),
      bottom: Math.min(box.bottom, rect.bottom),
    };
  }
  cache.set(element, box);
  return box;
}

function visible(element: Element): boolean {
  if (typeof element.checkVisibility === "function") {
    return element.checkVisibility({
      opacityProperty: true,
      visibilityProperty: true,
    });
  }
  const style = getComputedStyle(element);
  return style.visibility !== "hidden" && style.display !== "none";
}

export function captureGlyphs(): PageGlyph[] {
  const glyphs: PageGlyph[] = [];
  const clips = new Map<Element, Box>();
  const range = document.createRange();
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const text = node.nodeValue ?? "";
    const parent = node.parentElement;
    if (!parent || !text.trim()) continue;
    if (parent.closest("script, style, noscript, [data-egg-overlay]")) continue;
    if (!visible(parent)) continue;
    const style = getComputedStyle(parent);
    const font = `${style.fontStyle} ${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
    const upper = style.textTransform === "uppercase";
    const clip = clipOf(parent, clips);
    let index = 0;
    for (const char of text) {
      const start = index;
      index += char.length;
      if (!char.trim()) continue;
      range.setStart(node, start);
      range.setEnd(node, index);
      const rect = range.getBoundingClientRect();
      if (rect.width < 1 || rect.height < 4) continue;
      const cx = rect.left + rect.width / 2;
      const cy = rect.top + rect.height / 2;
      if (
        cx < clip.left ||
        cx > clip.right ||
        cy < clip.top ||
        cy > clip.bottom
      ) {
        continue;
      }
      glyphs.push({
        char: upper ? char.toUpperCase() : char,
        x: rect.left,
        y: rect.top,
        width: rect.width,
        height: rect.height,
        font,
        color: style.color,
      });
      if (glyphs.length >= LIMIT) return glyphs;
    }
  }
  return glyphs;
}
