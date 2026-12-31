/** Pure rules for the grid of app icons. */

/** The narrowest place that holds a 60px icon with air on both sides. */
const CELL_PX = 78;
/** From this width of a place, a name has room at any length. */
const ROOMY_PX = 92;
/** Average width of a letter at 12px. */
const LETTER_PX = 6.6;
const NAME_LINES = 2;

const MIN_COLUMNS = 3;
const MAX_COLUMNS = 5;

/** A name that would lose letters in a place this wide. */
function tooLong(name: string, cell: number): boolean {
  const letters = Math.floor((cell - 6) / LETTER_PX);
  const words = name.split(/[\s-]+/);
  return (
    words.some((word) => word.length > letters) ||
    name.length > letters * NAME_LINES
  );
}

/**
 * How many icons stand side by side: as many as fit, and one fewer when a
 * name needs the room and one fewer gives it.
 */
export function gridColumns(width: number, names: readonly string[]): number {
  const roomy = Math.floor(width / ROOMY_PX);
  const tight = Math.floor(width / CELL_PX);
  const wanted = Math.max(roomy, Math.min(tight, 4));
  const columns = Math.min(MAX_COLUMNS, Math.max(MIN_COLUMNS, wanted));
  if (columns <= MIN_COLUMNS || columns <= roomy) return columns;
  return names.some((name) => tooLong(name, width / columns))
    ? columns - 1
    : columns;
}

/** Where a key moves the focus to in a grid, or null when it does not. */
export function moveInGrid(
  key: string,
  index: number,
  count: number,
  columns: number,
): number | null {
  const last = count - 1;
  switch (key) {
    case "ArrowRight":
      return Math.min(last, index + 1);
    case "ArrowLeft":
      return Math.max(0, index - 1);
    case "ArrowUp":
      return index - columns >= 0 ? index - columns : index;
    case "ArrowDown": {
      if (index + columns <= last) return index + columns;
      // The last row can be short: its end is under every column.
      const row = Math.floor(index / columns);
      return row < Math.floor(last / columns) ? last : index;
    }
    case "Home":
      return 0;
    case "End":
      return last;
    default:
      return null;
  }
}

/** The first letter of a name, as a person counts letters. */
export function firstLetter(name: string): string {
  const trimmed = name.trim();
  if (trimmed.length === 0) return "?";
  const [first] = new Intl.Segmenter(undefined, {
    granularity: "grapheme",
  }).segment(trimmed);
  return (first?.segment ?? trimmed.charAt(0)).toLocaleUpperCase();
}
