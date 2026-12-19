"use client";

import { useSyncExternalStore } from "react";

import { captureGlyphs, type PageGlyph } from "@/components/eggs/glyphs";
import { markFound } from "@/components/eggs/store";
import type { EggId } from "@/types/eggs";

/** One showing of an egg. */
export interface EggPlay {
  id: EggId;
  /** Different for every showing, so a replay starts fresh. */
  key: number;
  seed: number;
  /** The page's own glyphs, read before the overlay covers them. */
  glyphs: PageGlyph[] | null;
}

const listeners = new Set<() => void>();
let current: EggPlay | null = null;
let count = 0;

function emit(): void {
  for (const listener of listeners) listener();
}

/**
 * Show an egg, and record it as found. One egg shows at a time; a trigger
 * while one is showing does nothing.
 */
export function playEgg(id: EggId): boolean {
  if (current || id === "teapot") return false;
  count += 1;
  current = {
    id,
    key: count,
    seed: Math.floor(Math.random() * 2 ** 31),
    glyphs: id === "gravity" ? captureGlyphs() : null,
  };
  markFound(id);
  emit();
  return true;
}

export function stopEgg(): void {
  if (!current) return;
  current = null;
  emit();
}

export function eggPlaying(): boolean {
  return current !== null;
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function usePlayingEgg(): EggPlay | null {
  return useSyncExternalStore(
    subscribe,
    () => current,
    () => null,
  );
}
