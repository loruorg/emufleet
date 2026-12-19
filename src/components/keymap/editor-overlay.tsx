"use client";

import { useRef } from "react";
import { useTranslation } from "react-i18next";

import type { EditorState } from "@/components/keymap/editor-state";
import {
  chipClass,
  inside,
  JoystickKeys,
  Ring,
  useControlLabel,
} from "@/components/keymap/markers";
import { clamp01, keyLabel } from "@/components/keymap/model";
import { cn } from "@/lib/utils";
import type { Control, Fraction } from "@/types/keymap";

/**
 * The controls on top of the screen, to select and drag. A joystick and aim
 * have a handle on the right of their ring to set the size; a swipe has a
 * handle at its end. A click on the screen away from a control clears the
 * selection. The device gets no input while the editor is open.
 */
export function EditorOverlay({ editor }: { editor: EditorState }) {
  const { t } = useTranslation();
  const label = useControlLabel();
  const root = useRef<HTMLDivElement>(null);
  const drag = useRef<{
    id: string;
    part: "body" | "size" | "end";
    pointer: number;
  } | null>(null);

  const fractionAt = (event: React.PointerEvent): Fraction | null => {
    const box = root.current?.getBoundingClientRect();
    if (!box || box.width === 0 || box.height === 0) return null;
    return {
      x: clamp01((event.clientX - box.left) / box.width),
      y: clamp01((event.clientY - box.top) / box.height),
    };
  };

  const start = (
    event: React.PointerEvent,
    id: string,
    part: "body" | "size" | "end",
  ) => {
    if (event.button !== 0) return;
    event.stopPropagation();
    event.preventDefault();
    editor.select(id);
    drag.current = { id, part, pointer: event.pointerId };
    root.current?.setPointerCapture(event.pointerId);
  };

  const onMove = (event: React.PointerEvent) => {
    const active = drag.current;
    if (!active || active.pointer !== event.pointerId) return;
    const point = fractionAt(event);
    if (!point) return;
    const control = editor.draft.controls.find((c) => c.id === active.id);
    if (!control) return;
    if (active.part === "body") {
      editor.change(control.id, round(point));
    } else if (active.part === "end" && control.kind === "swipe") {
      editor.change(control.id, { to: round(point) } as Partial<Control>);
    } else if (
      active.part === "size" &&
      (control.kind === "joystick" || control.kind === "aim")
    ) {
      const radius = Math.min(
        0.5,
        Math.max(0.02, Math.abs(point.x - control.x)),
      );
      editor.change(control.id, {
        radius: Math.round(radius * 1000) / 1000,
      } as Partial<Control>);
    }
  };

  const end = (event: React.PointerEvent) => {
    if (drag.current?.pointer !== event.pointerId) return;
    drag.current = null;
    if (root.current?.hasPointerCapture(event.pointerId)) {
      root.current.releasePointerCapture(event.pointerId);
    }
  };

  const selectedId = editor.selected?.id ?? null;

  return (
    <div
      ref={root}
      data-keymap-editor
      role="group"
      aria-label={t("keymap.editor.label")}
      className="absolute inset-0 touch-none bg-black/20 [container-type:size]"
      onPointerDown={(event) => {
        if (event.target === event.currentTarget) editor.select(null);
      }}
      onPointerMove={onMove}
      onPointerUp={end}
      onPointerCancel={end}
    >
      {editor.draft.controls.map((control) => {
        const selected = control.id === selectedId;
        const ringed = control.kind === "joystick" || control.kind === "aim";
        return (
          <div key={control.id}>
            {ringed ? (
              <Ring
                x={control.x}
                y={control.y}
                radius={control.radius}
                selected={selected}
              />
            ) : null}
            {control.kind === "joystick" ? (
              <JoystickKeys control={control} />
            ) : null}
            {control.kind === "swipe" ? (
              <SwipeLine
                from={control}
                to={control.to}
                selected={selected}
                onEnd={(event) => start(event, control.id, "end")}
              />
            ) : null}
            <button
              type="button"
              aria-label={`${t(`keymap.kind.${control.kind}`)} ${keyLabel(control.key)}`.trim()}
              aria-pressed={selected}
              onPointerDown={(event) => start(event, control.id, "body")}
              onKeyDown={(event) => nudge(event, control, editor)}
              className={cn(
                chipClass(selected),
                "cursor-grab outline-none focus-visible:ring-2 focus-visible:ring-white active:cursor-grabbing",
                control.kind === "joystick" && "h-3 min-w-3 px-0",
              )}
              style={
                control.kind === "joystick"
                  ? { left: `${control.x * 100}%`, top: `${control.y * 100}%` }
                  : inside(control.x, control.y)
              }
            >
              {control.kind === "joystick" ? "" : label(control) || "·"}
            </button>
            {ringed && selected ? (
              <button
                type="button"
                aria-label={t("keymap.editor.radius")}
                onPointerDown={(event) => start(event, control.id, "size")}
                className="absolute size-4 -translate-x-1/2 -translate-y-1/2 cursor-ew-resize rounded-full bg-white"
                style={{
                  left: `${(control.x + control.radius) * 100}%`,
                  top: `${control.y * 100}%`,
                }}
              />
            ) : null}
          </div>
        );
      })}
    </div>
  );
}

function round(point: Fraction): Fraction {
  return {
    x: Math.round(point.x * 1000) / 1000,
    y: Math.round(point.y * 1000) / 1000,
  };
}

/** Arrow keys move a selected control by 1% of the screen. */
function nudge(
  event: React.KeyboardEvent,
  control: Control,
  editor: EditorState,
) {
  const step = event.shiftKey ? 0.05 : 0.01;
  const move: Record<string, [number, number]> = {
    ArrowLeft: [-step, 0],
    ArrowRight: [step, 0],
    ArrowUp: [0, -step],
    ArrowDown: [0, step],
  };
  const delta = move[event.key];
  if (!delta) return;
  event.preventDefault();
  editor.select(control.id);
  editor.change(
    control.id,
    round({
      x: clamp01(control.x + delta[0]),
      y: clamp01(control.y + delta[1]),
    }),
  );
}

/** The line of a swipe and the handle at its end. */
function SwipeLine({
  from,
  to,
  selected,
  onEnd,
}: {
  from: Fraction;
  to: Fraction;
  selected: boolean;
  onEnd: (event: React.PointerEvent) => void;
}) {
  return (
    <>
      <svg
        aria-hidden="true"
        className="pointer-events-none absolute inset-0 size-full overflow-visible"
      >
        <line
          x1={`${from.x * 100}%`}
          y1={`${from.y * 100}%`}
          x2={`${to.x * 100}%`}
          y2={`${to.y * 100}%`}
          stroke="white"
          strokeWidth={selected ? 2 : 1.5}
          strokeDasharray="4 4"
        />
      </svg>
      <span
        onPointerDown={onEnd}
        className={cn(
          "absolute size-4 -translate-x-1/2 -translate-y-1/2 cursor-move rounded-full border-2 border-white bg-black/60",
          !selected && "pointer-events-none",
        )}
        style={{ left: `${to.x * 100}%`, top: `${to.y * 100}%` }}
      />
    </>
  );
}
