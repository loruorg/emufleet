"use client";

import type { IconName } from "@/components/icons";
import {
  createRegistry,
  type RegistryEntry,
} from "@/components/shell/registry";
import type { ShellValue } from "@/components/shell/shell-context";

/**
 * The command registry. A surface registers what it can do and never has to
 * own a button for it.
 */

export type CommandGroup = "apps" | "phones" | "view" | "system";

export interface CommandContext extends Pick<ShellValue, "setPane" | "show"> {
  /** Dismiss the palette. Call it before a long await, not after. */
  close: () => void;
}

export interface CommandEntry extends RegistryEntry {
  /** The line the user reads. Sentence case, verb first, no trailing period. */
  title: string;
  group: CommandGroup;
  /** Extra words the fuzzy match should hit. Never rendered. */
  keywords?: string[];
  /** A bare mark. No tile, no chip. */
  icon?: IconName;
  /** Right-aligned data hint: a port, a count, a size. Rendered in the data face. */
  hint?: (context: CommandContext) => string | null;
  /** Return false to show the entry greyed and refuse to run it. */
  enabled?: (context: CommandContext) => boolean;
  run: (context: CommandContext) => void | Promise<void>;
}

export const commands = createRegistry<CommandEntry>();

/* -------------------------------------------------------------------------
 * Fuzzy matching
 * ---------------------------------------------------------------------- */

export interface Match {
  score: number;
  /** Indices in the title that matched, for tonal highlighting. */
  positions: number[];
}

/**
 * Subsequence match with contiguity and word-start bonuses.
 *
 * Returns `null` when the query is not a subsequence of the haystack, so a
 * caller can drop the entry. An empty query matches everything at score 0.
 */
function fuzzyMatch(query: string, title: string, extra = ""): Match | null {
  if (query.length === 0) return { score: 0, positions: [] };

  const needle = query.toLowerCase();
  const primary = scan(needle, title.toLowerCase());
  if (primary) return primary;

  // Fall back to keywords, at a discount, so a keyword hit never outranks a
  // hit on the visible title.
  if (extra.length > 0) {
    const secondary = scan(needle, extra.toLowerCase());
    if (secondary) return { score: secondary.score - 40, positions: [] };
  }
  return null;
}

function scan(needle: string, haystack: string): Match | null {
  // A contiguous hit always beats a scattered subsequence. Without this, the
  // greedy walk below matches "theme" as t-h-e in "the" plus m-e much later,
  // and lights up the wrong letters.
  const compact = needle.replace(/\s+/g, "");
  const run = haystack.indexOf(compact);
  if (compact.length > 1 && run !== -1) {
    let score = 60 + compact.length * 4 - Math.min(run, 12);
    if (run === 0) score += 20;
    else if (isBoundary(haystack[run - 1])) score += 14;
    return {
      score: score - Math.floor(haystack.length / 12),
      positions: Array.from({ length: compact.length }, (_, i) => run + i),
    };
  }

  const positions: number[] = [];
  let score = 0;
  let at = 0;
  let previous = -2;

  for (const char of needle) {
    if (char === " ") continue;
    const found = haystack.indexOf(char, at);
    if (found === -1) return null;

    if (found === previous + 1) score += 8; // contiguous run
    if (found === 0)
      score += 12; // very start
    else if (isBoundary(haystack[found - 1])) score += 9; // word start
    score -= Math.min(found - at, 6); // distance penalty

    positions.push(found);
    previous = found;
    at = found + 1;
  }

  // Shorter titles win when the score is otherwise level.
  score -= Math.floor(haystack.length / 12);
  return { score, positions };
}

function isBoundary(char: string | undefined): boolean {
  return (
    char === undefined ||
    char === " " ||
    char === "-" ||
    char === "_" ||
    char === "."
  );
}

/** Rank entries against a query, dropping the ones that do not match at all. */
export function rankCommands(
  entries: readonly CommandEntry[],
  query: string,
): { entry: CommandEntry; match: Match }[] {
  return entries
    .map((entry) => ({
      entry,
      match: fuzzyMatch(query, entry.title, (entry.keywords ?? []).join(" ")),
    }))
    .filter(
      (row): row is { entry: CommandEntry; match: Match } => row.match !== null,
    )
    .sort(
      (a, b) =>
        b.match.score - a.match.score ||
        (a.entry.order ?? 100) - (b.entry.order ?? 100) ||
        a.entry.title.localeCompare(b.entry.title),
    );
}
