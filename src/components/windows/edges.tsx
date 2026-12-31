"use client";

import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useRef } from "react";

/** By compass direction, as the system and `windows/frame.rs` name them. */
const EDGES = [
  "North",
  "South",
  "West",
  "East",
  "NorthWest",
  "NorthEast",
  "SouthWest",
  "SouthEast",
] as const;
type Edge = (typeof EDGES)[number];

interface Drag {
  edge: Edge;
  /** Where the pointer went down, on the desktop. */
  x: number;
  y: number;
  /** How far it is from there now. */
  dx: number;
  dy: number;
  /** The last move that the backend got. */
  sent: { dx: number; dy: number };
  /** A move is on its way to the backend. */
  busy: boolean;
  first: boolean;
}

/** Send the newest move, one at a time. */
async function send(drag: Drag) {
  if (drag.busy) return;
  drag.busy = true;
  try {
    while (drag.sent.dx !== drag.dx || drag.sent.dy !== drag.dy) {
      drag.sent = { dx: drag.dx, dy: drag.dy };
      const { edge, first, sent } = drag;
      drag.first = false;
      await invoke("drag_device_window_edge", { edge, first, ...sent });
    }
  } catch (error) {
    console.warn("resize window", error);
  } finally {
    drag.busy = false;
  }
}

/**
 * The resize edges of a window without a frame. Where the system can resize
 * the window (`page` is false), a press hands the drag to it. Else the page
 * follows the pointer, and the backend keeps the shape.
 */
export function WindowEdges({ page }: { page: boolean }) {
  const drag = useRef<Drag | null>(null);

  const follow = (event: React.PointerEvent) => {
    const held = drag.current;
    if (!held) return;
    held.dx = event.screenX - held.x;
    held.dy = event.screenY - held.y;
    void send(held);
  };

  return EDGES.map((edge) => (
    <div
      key={edge}
      aria-hidden="true"
      data-edge={edge}
      className="device-window-edge"
      onPointerDown={(event) => {
        if (event.button !== 0) return;
        event.preventDefault();
        if (!page) {
          void getCurrentWindow().startResizeDragging(edge);
          return;
        }
        event.currentTarget.setPointerCapture(event.pointerId);
        drag.current = {
          edge,
          x: event.screenX,
          y: event.screenY,
          dx: 0,
          dy: 0,
          sent: { dx: 0, dy: 0 },
          busy: false,
          first: true,
        };
      }}
      onPointerMove={follow}
      onPointerUp={(event) => {
        follow(event);
        drag.current = null;
      }}
      onPointerCancel={() => {
        drag.current = null;
      }}
    />
  ));
}
