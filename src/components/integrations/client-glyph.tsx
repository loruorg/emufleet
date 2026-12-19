"use client";

import { cn } from "@/lib/utils";
import type {
  IntegrationCategory,
  IntegrationState,
} from "@/types/integrations";

/** Two capitals that tell clients apart inside one category. */
export function monogram(name: string): string {
  const words = name.split(/\s+/).filter(Boolean);
  if (words.length >= 2) {
    return `${words[0][0]}${words[1][0]}`.toUpperCase();
  }
  const word = words[0] ?? "";
  const capitals = word.replace(/[^A-Z]/g, "");
  if (capitals.length >= 2) return capitals.slice(0, 2);
  return word.slice(0, 2).toUpperCase();
}

/** The part of the tile that names the category. */
function CategoryMark({ category }: { category: IntegrationCategory }) {
  switch (category) {
    case "desktop-app":
      // A window: a title rule across the top.
      return <path d="M2 8.5H24" />;
    case "editor":
      // A page: the folded corner.
      return <path d="M18 3V9H24" />;
    case "editor-extension":
      // A plug-in: a notch in the top edge.
      return <path d="M10 3A3 3 0 0 0 16 3" />;
    case "cli":
      // A prompt in the top-left corner.
      return <path d="M5 6.5 7.5 8.5 5 10.5" />;
  }
}

/** The tile's outline. The editor page has its corner cut. */
function tilePath(category: IntegrationCategory): string {
  return category === "editor"
    ? "M8 3H18L24 9V19A6 6 0 0 1 18 25H8A6 6 0 0 1 2 19V9A6 6 0 0 1 8 3Z"
    : "M8 3H18A6 6 0 0 1 24 9V19A6 6 0 0 1 18 25H8A6 6 0 0 1 2 19V9A6 6 0 0 1 8 3Z";
}

/**
 * A client drawn as a tile with its monogram and a cable on the right.
 *
 * The plug is the state: away from the tile on a dashed cable when EmuFleet
 * is not in the client, seated when it is, and seated but hollow when the
 * entry needs an update. A missing client has a dashed tile. Adding a client
 * seats the plug over the fill duration; with reduced motion it is seated at
 * once.
 */
export function ClientGlyph({
  name,
  category,
  state,
}: {
  name: string;
  category: IntegrationCategory;
  state: IntegrationState;
}) {
  const seated = state === "added" || state === "stale";
  const absent = state === "absent";
  const solidPlug = state === "added";

  return (
    <svg
      viewBox="0 0 38 28"
      aria-hidden="true"
      className={cn(
        "h-7 w-[38px] shrink-0",
        absent ? "text-faint" : "text-ink",
      )}
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <g strokeDasharray={absent ? "2.5 2.5" : undefined}>
        <path d={tilePath(category)} />
      </g>
      <CategoryMark category={category} />
      <text
        x="13"
        y="18.5"
        textAnchor="middle"
        stroke="none"
        fill="currentColor"
        className="font-data"
        style={{ fontSize: "8.5px" }}
      >
        {monogram(name)}
      </text>
      {/* The socket in the tile's right edge. */}
      <path d="M24 11.5V16.5" />
      <g
        className="transition-transform duration-420 ease-out motion-reduce:transition-none"
        style={{ transform: seated ? "none" : "translateX(5px)" }}
      >
        <path d="M25.5 12.5H27.5M25.5 15.5H27.5" strokeWidth="1.2" />
        <rect
          x="27.5"
          y="10.5"
          width="5"
          height="7"
          rx="1.5"
          fill={solidPlug ? "currentColor" : "var(--panel)"}
        />
        <path d="M32.5 14H44" strokeDasharray={seated ? undefined : "2 2.5"} />
      </g>
    </svg>
  );
}
